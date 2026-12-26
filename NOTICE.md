# Notices

notvm is licensed under the MIT licence (see `LICENSE`).

The app carries these libraries, which it loads when a machine asks for the feature they give. They are used as they
come, unmodified (except virglrenderer, see below), and each licence is in the app under `Contents/Resources/Licenses`.

| Library | For | Licence |
| --- | --- | --- |
| libtpms | The security chip (TPM 2.0) of a machine | BSD-3-Clause |
| OpenSSL (libcrypto) | Used by libtpms | Apache-2.0 |
| libusb | Handing a USB device of the Mac to a machine | LGPL-2.1 |
| virglrenderer | 3D graphics | MIT |
| libepoxy | Used by virglrenderer | MIT |
| Mesa (KosmicKrisp) | Vulkan on Metal | MIT |
| Vulkan loader | Finds the driver | Apache-2.0 |
| SPIRV-Tools | Used by the driver | Apache-2.0 |
| Zstandard | Used by the driver | BSD-3-Clause |
| libxcb, libX11, libXau, libXdmcp, xcb-util-keysyms | Used by the driver | MIT |

virglrenderer is built from its released source with the patches in `patches/virglrenderer`, which make its Vulkan
renderer work on macOS and run it in a sandbox. The loader is from the Khronos Group: https://github.com/KhronosGroup/Vulkan-Loader.

libusb is loaded as a separate library, so it can be replaced with another build of it: put one at
`Contents/Frameworks/libusb-1.0.0.dylib` and sign the app again. Its source is at https://libusb.info.

The website's glass effect (site/glass.js) is adapted from nikdelvin/liquid-glass,
Copyright (c) 2025 Nikita Stadnik, MIT licence. The full notice is at the top of that file.

The files in `crates/notvm-venus/src/generated/` are written by `tools/venus-gen/venus-gen.py` from the Vulkan registry
`vk.xml`, Copyright The Khronos Group Inc., Apache-2.0 or MIT (https://github.com/KhronosGroup/Vulkan-Docs), and from
`VK_EXT_command_serialization.xml` and `VK_MESA_venus_protocol.xml` of venus-protocol, Copyright Google LLC, Apache-2.0
or MIT (https://gitlab.freedesktop.org/virgl/venus-protocol). The wire layout is venus-protocol's (MIT); the code is our
own.
