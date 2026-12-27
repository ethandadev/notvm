# DirectX on a Linux guest (feasibility, 16 December 2026)

The question: can a Linux guest on notvm run Windows games, that is Direct3D 9, 10, 11 and 12, the way Proton does on a
Linux PC? The guest is arm64, so there are two separate problems: the **x86 code** of a Windows game has to be
translated (FEX-Emu or box64 plus Wine), and the **Direct3D calls** have to reach Venus's Vulkan through DXVK (D3D9/10/11)
or VKD3D-Proton (D3D12).

**Since 1.3** the app's own KosmicKrisp offers `geometryShader` and `fillModeNonSolid`, the two features found missing below.
DXVK has not been tried on it. `VK_EXT_transform_feedback`, which D3D12 needs, is still missing. The rest of this page is as it
was measured in December 2026 with Homebrew's driver.

Short answer from what was measured in the lab VM:

- **The Vulkan device Venus gives the guest is one feature short of DXVK, and the shortfall comes from the Mac.**
  `geometryShader` and `fillModeNonSolid` are `false`, and DXVK v3.2.1 refuses the device because of them. The Mac's own
  Vulkan driver (KosmicKrisp) reports the same two as `false`, so this is Metal's, not notvm's or Venus's.
- **D3D12 is blocked one step earlier**: VKD3D-Proton v3.2 needs `VK_EXT_transform_feedback` (with query support), which
  Venus does not expose either.
- **With DXVK patched to stop requiring the two features, a D3D9 and a D3D11 program render correctly on the Venus
  device** (inside Wine, under x86 emulation, on the Mac's GPU). Games that actually use geometry shaders or wireframe
  fill would not work with that patch. How many real games that is was not measured.
- x86 emulation works: box64 (built from source, 0.4.4) runs 64-bit Wine in the guest. FEX: see the last section.

Everything below was run in the lab VM ([lab-vm.md](lab-vm.md), `--vulkan`, headless), 6 vCPUs and 8 GiB for the build
steps. Guest: Debian 13 arm64, Mesa 26.1.6 (backports), kernel 6.12.121. Host: M3 Max, macOS 26.6.2, KosmicKrisp 26.3.1.

## What the guest's Vulkan device offers

`vulkaninfo` in the guest (`scripts/lab-vm.sh ssh vulkaninfo`) shows two devices: `Virtio-GPU Venus (Apple M3 Max)`
(driver venus, Mesa 26.1.6, Vulkan 1.4.334, integrated GPU) and `llvmpipe` (lavapipe, a CPU renderer).

[scripts/bench/dx-check.py](../scripts/bench/dx-check.py) compares a `vulkaninfo` text against the requirements below
(`python3 -I scripts/bench/dx-check.py vulkaninfo.txt`).

### DXVK v3.2.1 (Direct3D 9, 10, 11)

Requirement list: the entries marked required in `src/dxvk/dxvk_device_info.cpp` of tag v3.2.1 (the release of 8 December
2026): the features `depthBiasClamp depthClamp dualSrcBlend fillModeNonSolid fragmentStoresAndAtomics fullDrawIndexUint32
geometryShader imageCubeArray independentBlend multiDrawIndirect multiViewport occlusionQueryPrecise robustBufferAccess
sampleRateShading samplerAnisotropy shaderClipDistance shaderCullDistance shaderImageGatherExtended shaderInt16 shaderInt64
shaderSampledImageArrayDynamicIndexing textureCompressionBC` plus Vulkan 1.1 to 1.3 features, and the extensions
`VK_EXT_depth_clip_enable`, `VK_EXT_robustness2` (robustBufferAccess2, nullDescriptor), `VK_KHR_load_store_op_none`,
`VK_KHR_maintenance5`, `VK_KHR_maintenance6` and `VK_KHR_swapchain`.

| | Venus device |
|---|---|
| Required features missing | **`fillModeNonSolid`, `geometryShader`** |
| Required extensions missing | none |
| Optional features missing (DXVK works around them) | `shaderFloat64`, `depthBounds`, `pipelineStatisticsQuery`, `transformFeedback` |

DXVK's own log says the same thing in the guest, before any game code runs:

```
info:  Found device: Virtio-GPU Venus (Apple M3 Max) (venus 26.1.6)
info:    Skipping: Device does not support required feature 'fillModeNonSolid'
```

Older releases (1.10.3, 2.4) also require both features. So there is no DXVK version to fall back to. The software device
(lavapipe) has both features and DXVK accepts it, slowly.

### VKD3D-Proton v3.2 (Direct3D 12)

Requirement list: its README and the `ERR(...)` checks in `libs/vkd3d/device.c` of tag v3.2 (4 December 2026): Vulkan 1.3,
all descriptor-indexing features with at least 1,000,000 update-after-bind descriptors (except uniform buffers),
`samplerMirrorClampToEdge`, `shaderDrawParameters`, `VK_EXT_robustness2` (robustBufferAccess2, robustImageAccess2,
nullDescriptor), `VK_KHR_push_descriptor`, maintenance5 and 6, and, in `vkd3d_init_device_caps`, **vertex attribute
divisors and transform feedback (with `transformFeedbackQueries`)**.

| | Venus device |
|---|---|
| Descriptor indexing, robustness2, push descriptors, maintenance5/6, 1,048,576 update-after-bind limits | present |
| `VK_EXT_vertex_attribute_divisor` | present |
| **`VK_EXT_transform_feedback` (`transformFeedback`, `transformFeedbackQueries`)** | **missing** |
| `VK_EXT_dynamic_rendering_unused_attachments` | missing (vkd3d-proton warns it is "required for correct operation") |
| Recommended: `VK_EXT_image_view_min_lod`, `VK_EXT_descriptor_buffer` | missing (`VK_EXT_mutable_descriptor_type` present) |

What happens when D3D12 is tried (the sample is [d3d12_init.c](../scripts/bench/dx-samples/d3d12_init.c)):

```
vkd3d-proton: Lacking support for transform feedback.
D3D12CreateDevice(11_0): 0x80070057        (E_INVALIDARG)
```

So Direct3D 12 does not start on Venus today, with the unpatched VKD3D-Proton. (My first attempt with a DXVK that
rejected the device first failed earlier, with "Failed to create DXGI factory"; that is DXVK's failure, not VKD3D's.) Whether
patching out the transform-feedback check would be enough was not tried; VKD3D-Proton uses transform feedback for
stream-output (a real D3D12 feature), so it is not a harmless check.

### The same two features are missing on the Mac's own Vulkan

`VK_DRIVER_FILES=/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json vulkaninfo` on the Mac itself
(KosmicKrisp 26.3.1, the driver Venus's render server uses) reports `geometryShader = false`, `fillModeNonSolid = false`
and no `VK_EXT_transform_feedback`. Venus only passes on what the host driver has. So fixing this in notvm is not a matter of
configuration: it is either KosmicKrisp (and Metal under it) gaining the features, or DXVK / VKD3D-Proton tolerating or
emulating their absence, which the projects do not do today. Why KosmicKrisp lacks them was not investigated here.

## Direct3D programs that were run

Two small programs, [d3d9_tri.c](../scripts/bench/dx-samples/d3d9_tri.c) and
[d3d11_tri.c](../scripts/bench/dx-samples/d3d11_tri.c), build a device, print the adapter, draw a green triangle on red
into a 256x256 target, read the pixels back, check them and time 300 frames (draw plus read-back, so it measures one
round trip to the GPU, not game speed). They were built in the guest with `x86_64-w64-mingw32-gcc` (Debian's
`gcc-mingw-w64-x86-64`) and run by 64-bit Wine 10.0 (Debian's amd64 package) under box64, in a fresh Wine prefix each time.

| Setup | D3D9 | D3D11 |
|---|---|---|
| Wine's own `wined3d` (translates to OpenGL, the virgl path) | **works**: "Red Hat VirtIO GPU (driver virgl.dll)", pixels right, 1,043 to 1,627 FPS | **fails**: `D3D11CreateDevice` returns 0x80004005, "None of the requested D3D feature levels is supported on this GPU with the current shader backend" (virgl gives OpenGL 2.1 compat / ES 3.0 only; D3D11 needs more) |
| DXVK 3.2.1, official release, on Venus | fails: no adapter, "Device does not support required feature 'fillModeNonSolid'" | fails: same, "Failed to create a DXGI factory" |
| DXVK 3.2.1, official release, on lavapipe (`DXVK_FILTER_DEVICE_NAME=llvmpipe`) | works, pixels right, 183 FPS | works, feature level 11_0 (maximum 11_1), pixels right, 1,355 FPS |
| DXVK 3.2.1 **patched** (the two features made optional), on Venus | **works**: "Virtio-GPU Venus (Apple M3 Max)", pixels right, 1,047 FPS | **works**: feature level 11_0 (maximum 11_1), pixels right, 851 FPS |
| VKD3D-Proton 3.2 (D3D12) on Venus | not applicable | `D3D12CreateDevice` returns E_INVALIDARG, "Lacking support for transform feedback" |

The patch is two lines in `src/dxvk/dxvk_device_info.cpp` (`geometryShader` and `fillModeNonSolid` from `true` to
`false` in the required-features list), built from the v3.2.1 tag in the guest with `meson` and `mingw-w64`
(`build-win64.txt`, no D3D8). It is an experiment to learn whether the rest of the stack works; it is not something to
ship, since a game that draws a mesh in wireframe or uses a geometry shader (D3D10 and 11 have them, and some effects,
particle systems and shadow passes use them) would break or draw wrongly.

The frame rates are not a speed result. The scene is one triangle and the time is dominated by the read-back; lavapipe
beating Venus on the D3D11 sample (1,355 against 851 FPS) says that a tiny round trip to the Mac's GPU costs more than
drawing a triangle on the CPU, as in the other round-trip measurements in [benchmarks.md](benchmarks.md). A real game needs a
real test, and none was run: no Windows game was installed or downloaded.

## x86 translation

- **box64** works. The Debian 13 package (0.3.4) crashes on startup of `wineboot` when its dynamic recompiler is on
  (`Unhandled illegal instruction`); with `BOX64_DYNAREC=0` (an interpreter) it runs but slowly, and there DXVK aborted in
  Wine's Vulkan loader (`dlls/winevulkan/loader.c:372`, an assertion) right after listing instance extensions. Built from the
  official tag **v0.4.4** (2 August 2026, `cmake -DARM_DYNAREC=ON`, 1 minute 27 seconds on 6 vCPUs, no patches) with the
  recompiler on, all the results in the table above were obtained, including the Vulkan ones. So: use a current box64,
  not the distribution's.
- **FEX-Emu**: see below.

## FEX-Emu

FEX's official binaries are an Ubuntu PPA and an install script for Ubuntu, so for Debian it has to be built from source.
Built here from the tag FEX-2612.1 (11 December 2026, with its submodules, 1.6 GB), with clang 19.1.7, lld, Ninja,
`-DBUILD_FEXCONFIG=False` (the Qt configuration tool) and no tests. 348 build steps, which took 41 seconds by the guest's clock on
6 vCPUs (this is shorter than expected and was not investigated). The build gave `FEX`, `FEXServer`,
`FEXRootFSFetcher` and the other tools.

FEX needs an x86-64 RootFS on arm64 (it refuses to start without one: "RootFS path doesn't exist. This is required on AArch64
hosts").

The Mac lost its internet connection (the host's own `curl https://github.com` failed, and the guest's TCP failed with
it; DNS and ping still answered) before the RootFS could be fetched with `FEXRootFSFetcher`, so no official RootFS was
tried. As a stand-in, a RootFS was made by copying the guest's own amd64 multiarch libraries, the dynamic loader and
Debian's `wine64:amd64` into a directory (1.2 GB), with `{"Config":{"RootFS":"..."}}` in `~/.fex-emu/Config.json`.

- `FEX /usr/lib/wine/wine64 --version` prints `wine-10.0 (Debian 10.0~repack-6)`: FEX runs x86-64 Linux programs in the
  guest, and Wine's own `wineserver64 --help` runs too.
- `FEX /usr/lib/wine/wine64 wineboot --init` exits with status 127 after 60 ms and prints nothing, even with
  `WINEDEBUG=err+all`, so no Wine prefix was created. Not diagnosed. It may be the stand-in RootFS (an incomplete one is
  the usual cause of a silent failure) rather than FEX, which is why the official RootFS is the thing to try first when
  the network is back.
- Nothing Direct3D was run under FEX. FEX has no thunk for the host's Vulkan in this build (no `-DBUILD_THUNKS`, and the
  RootFS has only the guest's amd64 Mesa), so a DXVK run would need the amd64 Venus driver in the RootFS.

So the FEX result is: it builds from source on Debian 13 in a minute and runs x86-64 Linux binaries; a Wine session under
it was not reached. box64 is the translator these results were taken with.

## What it would take

- **To get DXVK on Venus**: KosmicKrisp has to offer `geometryShader` and `fillModeNonSolid` (a Mesa-side or Metal-side change; not investigated), or DXVK needs a mode that tolerates their absence. The
  patch above is the quick way to try games; the failure mode is a game that needs a geometry shader.
- **To get VKD3D-Proton (D3D12) on Venus**: `VK_EXT_transform_feedback` on the host (also absent from KosmicKrisp) and
  `VK_EXT_dynamic_rendering_unused_attachments`.
- **Not Venus-specific, but needed for real games**: a fast x86 layer (box64 with the recompiler on, or FEX with a
  RootFS), Wine or Proton, a Windows game to test, and a way to check frame rates under it. None of those was done
  beyond the samples above.
- A different route is Apple's own Game Porting Toolkit / D3DMetal on macOS, which does not go through the guest at all.
  It was not looked at here.

## Reproducing

The scripts and samples are in [scripts/bench/](../scripts/bench) (`dx-check.py`, `dx-samples/`). Downloads, all from the
projects' own release pages or Debian: DXVK v3.2.1 (release tarball, sha256
`18798917339c189a6b310f7f72a52fb85bbffc3b2c947b7934b5d271e522405c`, matching GitHub's digest), VKD3D-Proton v3.2
(`vkd3d-proton-3.2.tar.zst`, sha256 `48c7bec7ce0846d045d97998a66a9d1a34bc7643ef6dae75a3cb81e810d08d9b`), box64 v0.4.4
and FEX-2612.1 (git tags), and Debian trixie packages (`wine64:amd64`, `libwine:amd64`, `gcc-mingw-w64-x86-64`, `box64`,
`debootstrap`).
