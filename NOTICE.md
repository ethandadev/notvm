# Notices

notvm is licensed under the MIT licence (see `LICENSE`).

The app carries these libraries, which it loads when a machine asks for the feature they give. They are used as they
come, unmodified (except virglrenderer and Mesa, see below), and each licence is in the app under `Contents/Resources/Licenses`.

| Library | For | Licence |
| --- | --- | --- |
| libtpms | The security chip (TPM 2.0) of a machine | BSD-3-Clause |
| OpenSSL (libcrypto) | Used by libtpms | Apache-2.0 |
| libusb | Handing a USB device of the Mac to a machine | LGPL-2.1 |
| virglrenderer | 3D graphics | MIT |
| libepoxy | Used by virglrenderer | MIT |
| Mesa (KosmicKrisp) | Vulkan on Metal | MIT, with parts under BSD-2-Clause and BSD-3-Clause |
| Vulkan loader | Finds the driver | Apache-2.0 |
| SPIRV-Tools | Used by the driver | Apache-2.0 |
| Zstandard | Used by the driver | BSD-3-Clause |

virglrenderer is built from its released source with the patches in `patches/virglrenderer`, which make its Vulkan
renderer work on macOS and run it in a sandbox. The loader is from the Khronos Group: https://github.com/KhronosGroup/Vulkan-Loader.

The Vulkan driver is built by `scripts/build-kosmickrisp.sh` from the released source of Mesa 26.3.2
(https://archive.mesa3d.org) with the patches in `patches/mesa-kosmickrisp`.

`Contents/Frameworks/libNotvmLive.dylib`, which makes a frozen picture of a machine's screen touchable, is notvm's own
and under its licence. It carries nothing of others: what reads the picture is macOS.

libusb is loaded as a separate library, so it can be replaced with another build of it: put one at
`Contents/Frameworks/libusb-1.0.0.dylib` and sign the app again. Its source is at https://libusb.info.

The website's glass effect (site/glass.js) is adapted from nikdelvin/liquid-glass,
Copyright (c) 2025 Nikita Stadnik, MIT licence. The full notice is at the top of that file.
