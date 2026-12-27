# Windows 3D and DirectX: what it takes

Research of 15 December 2026, for steps 3 to 8 of [graphics-plan.md](graphics-plan.md). Later changes to notvm are noted where they matter. Nothing here was run: no
virtual machine was booted, and nothing from UTM was executed. The driver package was unpacked and read (`unzip -l`,
`strings`, `openssl pkcs7`, `file`), and the sources of UTM's repositories were read through `gh`. Where a claim is
inferred rather than read, it says so.

## The short version

- UTM's Windows driver (`viogpu3d`) is a WDDM kernel driver for the virtio-gpu PCI device that notvm already presents
  (1af4:1050), plus two user-mode drivers: **Venus** (Vulkan, capability set 4, which notvm's host already speaks) and
  **Neptune** (Direct3D 11 and 12, capability set 7, which it does not).
- The package in release v0.6 is **signed by Microsoft** (attestation signing), not test-signed. It needs no test mode.
  The graphics plan says otherwise; that was wrong for this release. See "Signing".
- Neptune is a remote-procedure protocol for the D3D COM interfaces, not a command stream a host GPU can replay. The
  host must have a real D3D implementation to hand it to. On Apple silicon UTM uses **DXMT** (Direct3D 11 and 10 only,
  LGPL-2.1) or Apple's **D3DMetal** (Direct3D 12, x86-64 only, so under Rosetta, and not redistributable).
- Realistic: Vulkan in Windows (days to weeks), Direct3D 11 (weeks), Direct3D 12 (months, and it depends on Apple's
  framework, which cannot be shipped). None of it can be hidden on a `--stealth` machine.

## What was downloaded

`viogpu3d-arm64x-signed.zip` from `github.com/utmapp/viogpu-wddm`, release `v0.6` (published 17 November 2026): 2,784,710
bytes, sha256 `723131a1d0a8b7f01037b7efe3b6ac7b90f034734460885fba0edd7d8c75425f` (matches the digest GitHub lists).
The repository was cloned at commit `d25bb08c4a`, the one the INF names. Neither was run.

| File (in `drivers/viogpu3d/`) | Bytes | What it is (from `file`) | sha256 |
| --- | ---: | --- | --- |
| `viogpu3d.sys` | 230,040 | ARM64 kernel driver | `24824d4df669987313f06c382e39db2866f408c213b6cbca916a2e01f342d31b` |
| `viogpu3d.inf` | 4,539 | setup information | `b5b05426e733c81f3991c195be01423f72ad80fac97cdde9b5d2e6198c8602c2` |
| `viogpu3d.cat` | 16,720 | security catalog, signed by Microsoft | `f939b90f49d7cd25b9170aff31289829c9bb61df11565a89058a7bbb644ecbc9` |
| `neptune_umd.dll` | 35,992 | ARM64X front DLL for Direct3D | `22b235b484210ee881012b107a28abb406a44f1d38424dec7fb096bd35c5c3be` |
| `neptune_umd_arm64.dll` | 1,345,176 | native ARM64 Direct3D driver | `358020d083db0a99c23bcd55bbd134cf310c9bffb832ed1cd61f86eb2510012b` |
| `neptune_umd_ec.dll` | 1,385,632 | the x64-emulation view (ARM64EC; `file` says x86-64) | `be1c181488e5a90188361318261f373a17d3f53131bcf8e0e8aabc64af3dea14` |
| `neptune_umd_x86.dll` | 1,202,840 | 32-bit x86 Direct3D driver (WOW64) | `94230571c1f8c713797bb4c216f6f06767f9a466f3810161563d03ec3af8655d` |
| `vulkan_virtio.dll` | 245,920 | ARM64X front DLL for Vulkan (Venus) | `48d77f79a99a7ce23213cdc0c219b202ed3f8323b1250cc9dcdf3217a42f8167` |
| `vulkan_virtio_arm64.dll` | 1,727,128 | native ARM64 Venus driver | `daaed348725189f8a411abe2b7034b98b462319cb37630b29716254b73519b32` |
| `vulkan_virtio_ec.dll` | 1,534,104 | Venus, x64-emulation view | `b3e6d7a914fc2f9824f05adf52da9d11b9163c2662be956fb2043141b1a698c9` |
| `virtio_icd.json` | 215 | Vulkan loader manifest (API 1.4.340) | `4f3e176091710d854581222e72f9e7d25f52eb660e3da1e8475580131c243ed2` |
| `vgpusrv.exe` | 206,488 | ARM64 service that applies resolution changes | `e2134c7e9c23718f8cf7d6182591605e36e7a12c5227a90c22da250d6a6054ab` |
| `viogpuap.exe` | 205,976 | ARM64 agent the service starts in the user's session | `186208eb304786eaccc3abb605e5765c455b65f25764c848616f3536019b7b00` |

Built from viogpu-wddm `d25bb08c4a` and UTM's Mesa fork `68b837cda8` (INF header), driver version 100.6.101.58000.
Not downloaded: the other release assets (the guest-tools ISO of 146 MB and EXE of 81 MB, the x64 and display-only
packages), and no repository other than viogpu-wddm. UTM's other repositories were only read remotely.

## What the driver needs from the host

Read from `common/viogpu.h`, `shared/viogpum.h`, `viogpu3d/viogpu_adapter.cpp`, `common/viogpu_queue.cpp` and the INF.

**PCI.** The INF matches `PCI\VEN_1AF4&DEV_1050` (and the longer ID with subsystem 1100:1AF4, revision 01). notvm's
subsystem 17aa:2315 is matched by the short form. Display class. Two virtqueues (control, cursor). Interrupts: the INF
sets `MSISupported=0`, so plain INTx works (notvm has no MSI-X).

**Features.** Required, or the driver refuses to start (`VioGpuAdapter::StartDevice`, `viogpu_adapter.cpp` about line 626,
status `STATUS_UNSUCCESSFUL`, so the device shows an error in Device Manager): `VIRTIO_F_VERSION_1`,
`VIRTIO_GPU_F_VIRGL` (0), `VIRTIO_GPU_F_RESOURCE_BLOB` (3), `VIRTIO_GPU_F_CONTEXT_INIT` (4). Taken if offered:
`VIRTIO_F_ACCESS_PLATFORM`, `VIRTIO_GPU_F_RESOURCE_UUID` (2). The UUID command is declared but never sent, so it need
not be implemented. `F_EDID` is used for display modes.

**Capability sets** (asked with GET_CAPSET_INFO for every index below `num_capsets` in the device configuration):

| ID | Name | Used for | Needed |
| ---: | --- | --- | --- |
| 1 or 2 | virgl, virgl2 | a context named `virgl-gdi-blt` with 64 rings that does the kernel's copies to the screen (`VioGpuDevice` present path, `viogpu_device.cpp` about line 100: "no virgl capset for blt present" fails the present) | one of them, always |
| 4 | Venus | Vulkan (`vulkan_virtio.dll`) | for Vulkan |
| 7 | Neptune | Direct3D 11/12 (`neptune_umd*.dll`) | for Direct3D |
| 3, 5 | gfxstream, cross-domain | declared in the headers, no use found | no |

The Neptune capset is 64 bytes: `wire_format_version`, `caps_flags`, 13 reserved words (`src/neptune_hw.h` in UTM's
virglrenderer). Flags: D3D12 present, TBDR, extended resource sharing, mappable default buffers, shader cache, DXIL
accepted (D3DMetal yes, DXMT no), external D3D11 buffers. A clear D3D12 bit makes the guest fail D3D12 device creation
locally. The Venus capset layout is upstream's (`common/venus_hw.h`).

**Shared memory.** One host-visible region, shared memory ID 1 (`VIRTIO_GPU_SHM_ID_HOST_VISIBLE`), in a BAR, as a 64-bit
shared-memory capability (type 8). The driver reports the whole region to Windows as a second memory segment, with
`CommitLimit` equal to its length, and carves it up itself (`ShmemAlloc`, `viogpu_adapter.cpp` around line 913). The
Neptune D3D12 heaps and "mappable" blobs live in it. This is what notvm's `blob.rs` `window_capability()` already
advertises (256 MiB when this was written, 4 GiB now).

**Commands.** All standard virtio-gpu: 2D create/unref/set_scanout/flush/transfer/attach/detach/get_edid, capset info and
get, `CTX_CREATE` (with `context_init` holding the capset ID, 64 rings), destroy, attach, detach, `RESOURCE_CREATE_3D`,
`TRANSFER_TO/FROM_HOST_3D`, `SUBMIT_3D`, `RESOURCE_CREATE_BLOB` (blob_mem GUEST and HOST3D; HOST3D_GUEST is defined, no
use found; flags MAPPABLE and SHAREABLE), `RESOURCE_MAP_BLOB`, `RESOURCE_UNMAP_BLOB`, and `SET_SCANOUT_BLOB`
(`VioGpuAllocation::FlushToScreen`, `viogpu_allocation.cpp` about line 877). **There are no custom virtio commands.** The
`VIOGPU_CMD_*` names in `shared/viogpum.h` (map blob by ID, gate, present wait) are the kernel driver's own packets, which
end up as the standard commands above or never leave the guest.

**Fences.** Commands may carry `FENCE | RING_IDX` (ring 0 is the CPU timeline). Rings 32 to 63 are "event rings": the host
must **hold back the used-ring answer of an empty fenced `SUBMIT_3D` until the GPU has really finished** (comment at
`viogpu_adapter.cpp` about line 1722; `npt_protocol_transport.h`, `NPT_EVENT_RING_BASE`). Windows' present and D3D12
fences depend on that being true.

**Neptune in the host.** In UTM's `virglrenderer` (branches `neptune`, `macos-next`; code under `src/neptune`, MIT,
Turing Software) the render server loads a native D3D library: `libdxmt-native.dylib` on the arm64 slice,
`libd3dmetal-native.dylib` on x86-64, selected by `NPT_BACKEND`. Context creation is flag `VIRGL_RENDERER_NEPTUNE`
(1 << 15) plus the render server. The protocol is generated, one header per D3D11/D3D12/DXGI interface, with a small
hand-written transport (rings in blobs, reply stream, event bridge, shared textures, feedback memory).

## How notvm differs today

The table is how things stood for the research. Since then, on the host side and **without Windows**:

| Gap | Now |
| --- | --- |
| 2 (part) | One list says which capability sets are offered, so capset info, capset get and the count in the device configuration agree. Venus's set is refused when Vulkan is not running. Capset 7 is still not offered. |
| 3 (part) | A context of a protocol the host does not speak (any capset in `context_init` but virgl's or Venus's) is refused, not made as an OpenGL one. Contexts are still Venus or OpenGL. |
| 6 | `SET_SCANOUT_BLOB` is handled: one scanout, the four 32-bit RGB formats of 2D, any stride and offset that stay inside the blob. A blob of guest memory, or a mappable one of host memory, is copied to the window by the CPU at each flush. |

Tried: unit tests with good and bad input, the random-command test with and without the renderer, and a Debian 13 guest
with Vulkan on, where a program put a blob of guest memory on the screen through KMS (padded rows and an offset into the
blob) and then flushed a change to part of it. Both pictures were right. The Venus programs tried in that guest still
ran. **Not tried:** Windows, and a blob of host memory shown on the screen by a guest.

Still missing for the Windows driver, besides what the table says:

- **A switch.** Gap 1 is unchanged: blob and context-init come with `NOTVM_VULKAN` only, and they stay that way, because
  offering them changes what a Linux guest's Mesa does. The app passes neither `NOTVM_3D` nor `NOTVM_VULKAN` to a
  Windows machine (`Library.swift` `environment(for:)`), so a try means the command line with both set, or an app change.
- A scanout blob of host memory that the guest did not make mappable is refused: there are no pixels to copy.
- A cursor image that is a blob is refused; only pictures can be a cursor. Whether the driver does that was not read.
- The copy costs a whole frame of CPU time per flush of a whole frame. Not measured.
- `blob_mem` HOST3D_GUEST (gap 8) is not taken. No use of it was found in the driver.

Read from `crates/notvm-devices/src/virtio_gpu/` and `crates/notvm-devices/src/virgl.rs`. Already right: PCI identity and
class, `F_VERSION_1 | F_EDID | F_VIRGL`, `F_RESOURCE_BLOB | F_CONTEXT_INIT` when Vulkan is on, shared memory region 1
as BAR 2, standard blob create/map/unmap, ring-fenced held answers for Venus, 2D and virgl commands, EDID, resize events.

| # | Gap | Where |
| --- | --- | --- |
| 1 | Blob and context-init features are offered only with `NOTVM_VULKAN` set, so the Windows driver fails to start on a default 3D machine. It must be on whenever the guest is Windows. | `mod.rs` `common()` (the `vulkan` term, about line 772); `with_irq` (about line 601) |
| 2 | Capset 7 is not offered. `CAPSETS = [1, 2, CAPSET_VENUS]`; the count in the device configuration is a literal 2 or 3. | `accel.rs` line 26, `capset_info()`, `capset()`; `mod.rs` device configuration read (about line 882) |
| 3 | A context is Venus or OpenGL, nothing else. `CTX_CREATE` tests `context_init & 0xff == CAPSET_VENUS`; `vulkan_context_create` hardcodes capset 4. | `accel.rs` `CMD_CTX_CREATE` arm (about line 264); `virgl.rs` `vulkan_context_create` (about line 480) |
| 4 | Context fences and `SUBMIT_3D` take the Venus path only where `gl.is_vulkan(context)`; a Neptune context needs the same ring-fence holding. The held-reply machinery itself (`hold_context`, `context_held`, `finished_fences`) is reusable. | `accel.rs` `execute_3d()` (about line 99); `virgl.rs` `is_vulkan`, `submit`, `finished_fences` |
| 5 | `virgl_renderer_init` is called with `USE_VENUS \| USE_RENDER_SERVER` only. Upstream 1.3.0, which `scripts/build-virgl.sh` builds, has no Neptune flag, capset or code. | `virgl.rs` `Virgl::new` (about line 418); `scripts/build-virgl.sh` |
| 6 | `SET_SCANOUT_BLOB` (0x10d) is not handled and falls to `ERR_UNSPEC`. The driver uses it for every blob allocation it shows. | `accel.rs` `command_3d()` default arm; `mod.rs` `set_scanout()` only knows 2D resources |
| 7 | The presenter draws from an OpenGL texture (`resource_get_info().tex_id`, CGL). A Neptune picture is a Metal or D3D texture and has no OpenGL one. QEMU gets it through `virgl_renderer_create_handle_for_scanout` as a Metal texture. notvm would need a Metal path to its window. | `virgl.rs` `present()` (about line 766) |
| 8 | `create_blob` refuses unless `gl.has_vulkan()`, and only takes blob_mem GUEST and HOST3D, not HOST3D_GUEST. | `blob.rs` `create_blob()` (about line 112) |
| 9 | Windows treats the shared-memory window as a fixed memory segment that D3D12 heaps and upload rings come out of. It was 256 MiB (probably too small for games) and is now 4 GiB (`WINDOW_SIZE`). Whether Windows copes with it is not measured. | `blob.rs` `WINDOW_SIZE`, `window_capability()` |
| 10 | Limits sized for Linux: 65,536 resources and a quarter of the Mac's memory (at least 3 GiB) on the GPU, 512 MiB each, 4096 blobs, requests of about 1 MiB. Windows with a game may hit them. Not measured. | `accel.rs` `MAX_HOSTED*`; `blob.rs` `MAX_BLOBS`; `mod.rs` `MAX_REQUEST` |
| 11 | Suspend: `journal.rs` records OpenGL contexts to rebuild them. A Neptune context holds a live D3D device on the host and cannot be replayed from commands, so a machine with one open could not be suspended, as with Venus today (`vulkan_in_use()`). | `journal.rs`; `virgl.rs` |
| 12 | No MSI-X and one interrupt line. Works (the INF disables MSI) but every completion on every ring shares one level interrupt. Latency, not correctness. | `mod.rs` `common()` (`0xffff`) |
| 13 | Host libraries: nothing for Direct3D is built or bundled. `libdxmt-native` and the Neptune-enabled virglrenderer would be new dependencies, with the render server's sandbox patch (0007) and the Mach-memory patch (0006) rebased onto UTM's tree. | `patches/virglrenderer/`, `NOTICE.md` |

## Signing, test mode and stealth

`viogpu3d.cat` is signed with a leaf certificate "Microsoft Windows Hardware Compatibility Publisher", issued by
"Microsoft Windows Third Party Component CA 2014" (valid 13 May 2026 to 11 May 2027), with Microsoft's timestamp. That is
what Partner Center attestation signing produces, and `build-viogpu3d` has a `submit.ps1` for exactly that. Windows loads
such a driver with Secure Boot on and without test mode. So **no `bcdedit /set testsigning on`, no "Test Mode"
watermark, no certificate to import.** This was read from the certificate chain; installing it is the real test, and
`pnputil /add-driver viogpu3d.inf /install` will say. Only a build from source (README, "Signing") is test-signed and
needs test mode.

Consequences:

- The files cannot be edited, even to rename a string, without breaking the catalog. Any change means test mode, or an
  EV certificate and a Microsoft submission (the graphics plan's step 7).
- Microsoft or the signer could revoke it; the signer is Turing Software, LLC, whose name is also the INF `Provider`.
- Stealth is a separate problem and it stays unsolved. The guest sees PCI vendor 1af4, the device name "Red Hat VirtIO
  GPU 3D controller", chip type string "QEMU VIRTIO GPU", the "VioGpu Resolution Service", registry values under the
  display class, and a Direct3D adapter whose vendor ID is 0x1AF4. No setting hides that, and the driver is signed so it
  cannot be patched. `--stealth` adds the adapter only when `--gpu` asks for it
  ([stealth.md](stealth.md#stealth-with-3d)), and then this is what the guest sees. What is gained by the signing is only the absence of test mode, one tell fewer.

## The host's Direct3D layer

| Piece | Does | Licence | Can notvm build or bundle it |
| --- | --- | --- | --- |
| Neptune host (UTM virglrenderer `src/neptune`) | decodes the protocol, calls the D3D library | MIT (file headers) | yes, but the tree is UTM's fork of a macOS fork of virglrenderer, not upstream 1.3.0; the notvm patches need rebasing |
| Neptune guest (UTM Mesa fork, in the zip) | the Direct3D user-mode driver | MIT (Mesa) | already built and signed; use as it comes |
| **DXMT** (`utmapp/dxmt`, from `3Shain/dxmt`; `src/dxmt-native`) | Direct3D 11 and 10 on Metal, as a native library | LGPL-2.1 or later (CodeWeavers) | yes, as a separate dylib with its source offered, as libusb already is in `NOTICE.md`. Needs LLVM 15 (exact), Xcode 16 with the Metal toolchain, meson. It carries its own shader translator (`airconv`); it did not appear to need Apple's Metal Shader Converter, not verified. **No Direct3D 12.** |
| **D3DMetal** (`utmapp/d3dmetal-native` wrapper, Apple's `D3DMetal.framework`) | Direct3D 11 and 12 on Metal | wrapper MIT; the framework is Apple's, from the Game Porting Toolkit | **no**: not redistributable, x86-64 only so the whole host process runs under Rosetta, and notvm is an arm64 app. UTM's own docs: "D3DMetal supports DirectX 12 (when available). On Apple Silicon, D3DMetal requires Rosetta". The user would install it, and notvm would run an x86-64 render worker. |
| Venus host (virglrenderer + KosmicKrisp) | Vulkan | MIT | already in notvm |

UTM's documentation (`guest-support/windows.md`) says the driver is experimental, "game compatibility is currently
limited", and may cause instability. DXMT, not D3DMetal, is the only one that fits notvm's licence and architecture. It
gives Direct3D 11, which with Windows' own D3D9On12 and the Direct3D 10 path covers most older games, not Direct3D 12 ones.

## DirectX on Linux instead

Steam's Proton turns Direct3D 9/10/11 into Vulkan with DXVK and Direct3D 12 into Vulkan with vkd3d-proton. notvm's Linux
guest already has Vulkan 1.4 over Venus (628 for OpenGL and 714 for Vulkan in `graphics-plan.md`, no errors). So the host work
is zero. What stands in the way, none of it tested here:

- The guest is arm64. Steam and almost every game are x86-64, so they run under an emulator (FEX-Emu or Box64) in the
  guest. Practical, but another layer and its own bugs.
- DXVK and vkd3d-proton need a long list of Vulkan features and extensions (DXVK: roughly Vulkan 1.3 plus
  `robustBufferAccess2`, `nullDescriptor`, extended dynamic state, geometry and tessellation shaders for Direct3D 11
  feature level 11; vkd3d-proton: descriptor indexing, buffer device address, much more). Venus passes through only what
  the host driver has, and the host driver is KosmicKrisp over Metal, which is young and lacks features Metal does not
  have (geometry shaders and transform feedback are the usual ones). MoltenVK is known not to run vkd3d-proton.
  **Unknown until `vulkaninfo` in the guest is compared with those lists.** That comparison is an hour's work and
  decides whether this path exists at all.

## Ranked plan

Effort is for one person who knows this code, counted in working days, with the guess marked. Each step ends in
something that can be tested before starting the next.

| # | Step | Gets | Effort | Risk |
| ---: | --- | --- | --- | --- |
| 1 | In the Linux guest, run `vulkaninfo` and compare with DXVK's and vkd3d-proton's requirements (README lists). No code. | Whether Proton is possible at all | 0.5 | low |
| 2 | Windows, Venus only: turn 3D and Vulkan on for the Windows machine (gap 1; capset count and `SET_SCANOUT_BLOB` are done), try the INF on a **copy** of the installed disk. Vulkan from `vulkan_virtio.dll`, kernel blits through virgl. | Vulkan 1.4 apps in Windows; accelerated desktop compositing perhaps | 5 to 10 | medium: how Venus shows frames on Windows (WSI through the kernel driver's shared surfaces) was not read; the Mesa fork's Venus may be newer than notvm's virglrenderer 1.3.0 |
| 3 | Generalise contexts, fences and suspend bookkeeping over a "context kind" instead of Venus (gaps 3, 4, 11). | The shape step 4 needs; also cleans up Venus | 3 to 5 | low |
| 4 | Build UTM's virglrenderer with Neptune and `libdxmt-native` for arm64; rebase notvm's patches; capset 7 (gaps 2, 5, 13). Test with the Neptune capset and a DXMT-only context before the guest. | The host half of Direct3D 11 | 10 to 15 | high: a fork of a fork, LLVM 15 build, sandbox patch on a library that opens Metal and shaders |
| 5 | Present a Metal texture instead of an OpenGL one (gap 7); fences for event rings; tune sizes (9, 10). | Pictures on screen from Direct3D 11 | 8 to 15 | high: this is where a real implementation of the presentation, vsync and resize story lives |
| 6 | Windows soak: games, resize, suspend (refuse suspend with a Neptune context), hours of use, as step 1 of the graphics plan does for Linux. | "Little to no bugs" for Direct3D 11 | 15 and up | high |
| 7 | Direct3D 12 via D3DMetal in an x86-64 render worker under Rosetta, the user installing Apple's framework. | Direct3D 12 | 30 and up | very high; depends on Apple's licence and on Neptune's D3D12 being finished (UTM labels D3D12 "when available") |
| 8 | A different D3D12 path (vkd3d-proton over Venus on the host) | Direct3D 12 without Apple's framework | not estimated | unknown; depends on step 1's answer for KosmicKrisp |

Steps 1 and 2 are cheap and should go first. Step 1 can end the Proton idea in an hour; step 2 can end the Windows idea
if the driver does not start or Windows never shows a frame, before any work on Neptune.

## Verdict

- **Realistic now:** Vulkan in Windows through Venus (step 2), because the host half already exists. Expect rough
  edges: the driver is experimental and signed by a third party, and notvm's presenter was written for Linux.
- **Realistic with real work, months of part-time effort:** Direct3D 11 (and with it, through Windows' own layers,
  Direct3D 9 and 10) through Neptune and DXMT. The pieces exist and are permissively or LGPL licensed, but nobody has
  run them outside UTM's QEMU build, and the presenter, fences, suspend and sandbox work are ours.
- **Not realistic to promise:** Direct3D 12. UTM's own D3D12 depends on Apple's framework, which cannot be shipped, runs
  only under Rosetta, and is called unfinished in their documentation. It would be one better than Parallels, as the
  plan says, but it is the part most likely not to happen.
- **Not available with hiding:** none of this can be hidden under `--stealth`, with or without test mode. The adapter
  is a virtio device by design and its driver names itself.
- **Not tested at all:** the driver has not been installed, nothing was booted, and nothing says how fast any of it is.
  UTM calls its own result experimental.
