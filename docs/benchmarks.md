# Benchmarks

Graphics first, then [heat](#heat-what-an-idle-and-a-busy-machine-cost-the-mac-16-december-2026), [disk and
network](#disk-and-network-input-and-output-17-december-2026) and [the processor against the Mac
itself](#against-the-mac-itself-12-december-2026).

## Graphics

Measured on 15 December 2026: M3 Max, macOS 26, 4 guest cores, 4 GiB, Arch Linux ARM (Mesa 26.3, kernel 7.3.8) booted
through UEFI from a clone of the project's test image, headless, `--gpu` with `NOTVM_3D=1` (OpenGL through virglrenderer,
Homebrew's build). Run with [scripts/bench-gpu.sh](../scripts/bench-gpu.sh) ([how](../bench/README.md)). Each figure is the
median of three rounds of three seconds in one boot; two boots a build, alternating, and nobody else's virtual machine
running when each began (`pgrep -x notvm`; somebody else's `notvm` did run between the runs, and the script waited for it).
Differences under about 5% are noise here.

The scenes are in `scripts/bench/egl_bench.py`: OpenGL ES 3 drawn off screen into a 1280×720 framebuffer, written with
Python's ctypes so that nothing needs installing. **Synced** waits for the GPU after every frame, which is what glmark2
and vkmark do, so it measures the round trip between the guest and the Mac's GPU. **Free** waits after every eighth frame.

## What the change measured here does

The thread that runs the guest's GPU commands used to sleep 100 µs and look at the GPU's fence again; it now waits
inside `glClientWaitSync` on the oldest fence, so that it wakes when the GPU is done (commit "perf(gpu): wake the command
thread when the GPU's fence passes").

| Scene (frames a second) | Before | After | |
|---|---|---|---|
| clear, synced | 2,320 | 2,710 | +17% |
| 5,000 triangles, synced | 1,240 | 1,350 | +9% |
| fragment shader (64 loops a pixel), synced | 1,225 | 1,400 | +14% |
| 1 MiB texture upload, synced | 1,715 | 1,885 | +10% |
| clear, free | 18,590 | 21,490 | +16% |
| 5,000 triangles, free | 9,580 | 10,280 | +7% |
| fragment shader, free | 9,520 | 10,420 | +10% |
| 1 MiB texture upload, free | 4,960 | 5,090 | +3% |

Mean of the two boots' medians, rounded to five. The frames of the first two rows of the synced column are bound by the
round trip, about 0.37 ms now against 0.43 before; the Mac's own floor for a clear that waits for the GPU is about 0.32 ms
([graphics-plan.md](graphics-plan.md)), so there is little left to take from this path. Frames that are mostly GPU work
gain less. The program's own exit counters (`--timings`) show 458,805 and 489,255 data aborts for the same time and
rounds: the guest asked the GPU more often, as it did more frames. Nothing else about the guest's exits changed.

One more thing was tried and left out: after finishing work, spinning on the doorbell for 300 µs before sleeping. It
made no difference to any scene (2,770 and 2,657 against 2,730 and 2,810 frames a second on the synced clear) and costs
processor time, so it is not in the code.

## Waiting on the GPU, not the CPU, when OpenGL contexts alternate (20 December 2026)

Same lab VM as above (`--vulkan`, 2 vCPUs, 4 GiB, 1280x720, OpenGL on virgl), the Mac idle (load average 3 to 5, nothing
else running), the baseline binary and the new one booted one after the other, three runs each (SuperTuxKart once).

`sample` of the VM during glmark2 showed the thread that runs the guest's GPU commands busy 74% of the time, and 885 of
its 2,075 samples inside `glClientWaitSync` called from `Virgl::submit`. Whenever the next drawing came from another
context than the last (glmark2's, then Xorg's copy of its window, every frame), `submit` waited on the CPU for all earlier
drawing to finish before it decoded the next command. It now leaves that to the GPU: the callback that makes a context
current calls `glWaitSync` on the newest fence, so the decoding of the next commands overlaps the drawing.

| Test | Before (each run, median) | After (each run, median) | |
|---|---|---|---|
| glmark2 -s 1280x720 (score) | 441, 460, 501 (**460**) | 866, 1056, 1049 (**1049**) | 2.3x |
| vkmark --present-mode mailbox (score) | 185, 174, 209 (**185**) | 128, 205, 207 (**205**) | within noise |
| SuperTuxKart, 4 karts, 30 s (average FPS) | 111.9 (1 run) | 111.1 (1 run) | at the cap |

The scores are lower than the table above because it used 4 vCPUs; the two columns here are one machine. These runs were all made with the virtual machine under `taskpolicy -b` (efficiency cores); at normal priority glmark2 scores about 2,250, with no full-suite "before" at that priority (see the next section). glmark2 swings
by 10 to 15% between runs, so only the doubling is a finding. vkmark draws through Vulkan, whose frames reach the screen
as a texture that Xorg samples: the same profile shows 1,075 of the command thread's 2,374 samples there in
`glTexSubImage2D`, which Apple's driver spends on rearranging the whole 1280x720 picture into its tiled layout on every
frame (`vrend_resource_read_pages`, patch 0009 of virglrenderer). That is fixed by patch 0015, below. The vkmark figures
in this table (128 to 207) were taken with the virtual machine started under `taskpolicy -b`, which runs it on the
efficiency cores: see the next section for why they are not comparable with the 947 further down.

Since then the command thread no longer looks every 100 µs for Vulkan's fences either: with patch 0027 the renderer
process writes to a pipe when one is passed, and the thread sleeps on it. Measured on 27 December 2026 (M3 Max, KDE on
Wayland, 4 vCPUs, the same notvm with a renderer that cannot write and one that can, in turn, two runs of 20 s each,
other work on the Mac): **no difference beyond noise**.

| | Looking every 100 µs | Woken |
|---|---|---|
| vkmark 1280x720, vertex (FPS) | 1902, 1835 | 2003, 2219 |
| vkmark 1280x720, desktop (FPS) | 1543, 1644 | 2109, 1321 |
| vkmark `--present-mode fifo`, vertex (FPS) | 157, 162 | 162, 162 |
| the same, processor time of notvm (s) | 14.8, 10.7 | 11.1, 11.0 |
| vkcube, processor time of notvm (s) | 7.5, 8.9 | 8.7, 9.5 |

## Not copying Vulkan's pictures into OpenGL textures (20 December 2026)

**Why 205 and 947 differ.** The 205 (and the 128 to 207 above) is the same machine as 947, started under
`taskpolicy -b`, which the project asks of every benchmark so that the Mac stays quiet: at normal priority the same
library, binary and disk give 905 to 913 with 2 vCPUs. At `taskpolicy -b` they give 201 to 205. So the old figure was
never a regression of 947; it was the same code on the efficiency cores. Both columns below are given at both priorities.

**Cause, confirmed.** `sample` of the VM during `vkmark -b cube` (normal priority): the thread that runs the guest's GPU
commands had 2,250 of its 3,813 samples (59%) in `glTexSubImage2D`, called from `vrend_resource_read_pages`, and the
top of those stacks is `agxsTwiddleAddressCommon`: Apple's driver re-tiling the frame on the CPU. (At `-b`: 1,432 of
2,763, 52%.) Each Vulkan frame reaches Xorg as pages of GPU memory that the VMM has mapped, and patch 0009 filled the
texture Xorg samples from them with a full upload, once for each lot of commands that used the picture.

**What was tried.** A small C program on the same GL context type (Apple M3 Max, OpenGL 4.1 core), 1280x720 BGRA,
uploading from pages mapped from a Mach memory entry as the VMM does, then drawing from the texture:

| Way to get the pages into a texture | One frame | Notes |
|---|---|---|
| `glTexSubImage2D` (what 0009 does) | 0.83 ms | the CPU re-tiles 3.5 MiB |
| `GL_APPLE_client_storage` and `GL_STORAGE_SHARED_APPLE` | 0.07 ms, but **stale** | the driver snapshots at first use: 1,999 of 2,000 later changes did not show |
| the same, refreshed with `glTexSubImage2D` before each use | 0.84 ms | the refresh is a copy again |
| an IOSurface over the pages (`IOSurfaceAddress`), bound with `CGLTexImageIOSurface2D`, copied by the GPU into the texture | **0.12 ms**, always fresh | |

Presenting a full-screen blob straight to the window does not apply: Xorg composites the frame into its own screen
whatever the program does, so there is no blob to hand over. Uploading only what changed needs a scan of the pages as
slow as the upload, and the texture is already filled only when a frame is drawn (frames nobody draws cost nothing).

**What patch 0015 does.** When a picture in mapped pages is 4 bytes a pixel BGRA (`B8G8R8A8` or `B8G8R8X8`), it makes an
IOSurface whose memory is those pages (the surface's base address must equal the pages and its pitch the picture's, or
it is dropped) and a rectangle texture of that; when the picture is used it copies it into the picture's ordinary
texture with `glBlitFramebuffer`, so shaders and everything else see the same texture as before. What it needs:
the pages start on a page boundary (16 KiB here; they do, being a Mach mapping), the row pitch is a multiple of 16 bytes,
and the pitch times the height, rounded up to a page, fits in the pages. Anything else (other formats, other pitches, a
conditional-render query active, no IOSurface, or `VREND_PAGES_UPLOAD` set in the environment) uploads as before.
Synchronisation is unchanged in kind: the copy is queued in the same GPU stream at the same point where the upload was,
once for each lot of commands; the guest still orders Vulkan's finished frame before the commands that use it. What
changed is that the pages are read when the GPU runs the copy, a moment after the command thread decodes it, not at
decode time. A Vulkan program that rewrote the same buffer within that moment would show; the guest's swapchain frees a
buffer only after a round trip through Xorg, which is far longer, and none was seen (below).

Same lab VM, 2 vCPUs, 4 GiB, 1280x720, `--vulkan`, the same `notvm` binary, the two libraries built from the same source
(patch 0015 left out for "before"), one boot each, three runs of vkmark in a row, glmark2 and SuperTuxKart once, the Mac
otherwise idle (load average 2 to 4 before each run; 5 to 6 at the start of the first `-b` run). Medians.

| Test | Priority | Before: patches to 0014 | After: with 0015 | |
|---|---|---|---|---|
| vkmark --present-mode mailbox (score) | normal | 913, 907, 905 (**907**) | 1466, 1465, 1465 (**1465**) | 1.62x |
| vkmark --present-mode mailbox (score) | `taskpolicy -b` | 205, 201, 202 (**202**) | 280, 259, 260 (**260**) | 1.29x |
| glmark2 -s 1280x720 (score) | normal | 2254 (1 run) | 2259 (1 run) | same |
| SuperTuxKart, 4 karts, 30 s (average FPS) | normal | 118.4 (1 run) | 118.3 (1 run) | at the cap |

Profile of the command thread during `vkmark -b cube`, normal priority, 5 s: before, 2,250 of 3,813 samples in
`vrend_resource_read_pages`; after, 73 of 3,703 (the copy), the rest waiting for the GPU (`glClientWaitSync`) or for
work. The thread is no longer the limit: what is left at `-b` is the guest's two vCPUs on efficiency cores. At normal
priority vkmark is now at about 0.68 ms a frame. glmark2 and SuperTuxKart draw in OpenGL, whose pictures are not in
mapped pages, so they are the same within noise, as they should be. (The 1,049 of the section above was taken at `-b`; at normal
priority glmark2 scores about 2,250.)

Pictures, before and after (guest screenshots, `scripts/lab-vm.sh shot`): the desktop, `vkcube`, `vkmark` (desktop and
cube scenes), `glxgears` and `glmark2` each look the same with both libraries, with the right colours (teal and grey
cube, a blue ring, a red, green and blue set of gears) and no swapped channels; `vkcube` resized while running to
900x700, 320x240, 333x201 (a row pitch that is not a multiple of 16, so uploaded), 1001x601 and 640x480 showed a whole
new picture each time and no leftover of the old size; two screenshots of a stopped `vkcube` are byte for byte the
same; eight screenshots in a row of a running one each show a whole cube. Screenshots one second apart cannot show a
tear that lasts a frame; none was seen, and that is all this shows. With `VREND_PAGES_UPLOAD=1` the new library runs
vkmark's cube scene at 935 against 1,473 without, which is the old path's speed, so the fallback works.

Not checked: which of the resizes above used the surface and which uploaded (no counter was added); 0 A.D. or
Blender, which also draw into Vulkan swapchains; a window shown on the Mac (`--window`), where the presenter's own copy
into the layer's IOSurface runs as well; the `IOSurfaceAddress` property is not documented by Apple, so a later macOS
may refuse it, in which case the library quietly uploads as before.

## Frames in the window (27 December 2026)

Apple M3 Max, its own 120 Hz display, Debian 13 guest (kernel 6.12) with 3D, the window 1920×1200. Other test
machines and builds ran meanwhile (load average 16 to 40). `NOTVM_FRAME_TIMES=1` makes the window say every five
seconds how its pictures fell among the screen's refreshes; `scripts/bench/flips.py` flips pages in the guest at a
known rate. What is counted is what was handed to the window server. The meter of these runs counted one picture too
many in each report's rate; the single rates below are worked out again from the gaps (0.2 a second less), not measured
again, and the ranges, given in whole pictures, stand.

| The guest flips | Pictures a second | Refreshes from one picture to the next | Without the display link (`NOTVM_VSYNC=0`) |
|---|---|---|---|
| 60 a second | 60.0 | 2, all 301 of a report | 60.0 a second |
| 120 a second | 120.0 and 113.6 | 1 for 602 of 602, then 1 for 538 and 2 for 32 | 77 to 81 a second |
| as fast as it can (277 a second) | 105 to 107 | 1 for 519 and 516, the rest longer (the Mac busy) | 85 to 109 a second |
| `glxgears` drawing over 1,000 times a second | 120.0 | 1, all 602 of a report | not measured |

**The guest's flush is not tied to the display**, and on this kernel cannot be from the Mac: it asks for no fence with
the flush of what a screen shows (none of thousands, from Xorg on virgl, from page flips of dumb buffers, or of
guest-memory blobs), so its page flip is done before the adapter has answered. Flips as fast as it can ran at 250 to
310 a second with dumb buffers and 700 with blobs on a mode of 120 Hz. A guest keeps to the screen only by the rate
the adapter claims, on a clock of its own.

### The layer against a Metal layer, in full screen

`scripts/bench/present.swift`, four runs of four seconds each, one picture a refresh, times from handing over to being
on the screen as ScreenCaptureKit and Metal tell them (p50):

| Picture | Core Animation layer (as the window does) | `CAMetalLayer`, captured | `CAMetalLayer`, Metal's own time, captured or not |
|---|---|---|---|
| 1920×1200, scaled to the screen | 8.8 ms | 6.3 and 8.8 ms | 14.1 to 16.6 ms |
| 3456×2234, the screen's own | 8.8 ms | 6.4 and 8.8 ms | 14.2 to 22.7 ms |

Handing over costs about 0.05 ms either way, and the Metal layer adds a copy by the GPU of 0.1 to 0.4 ms. A Metal
layer is not a refresh earlier: both are within one, so the window keeps the layer. Not tried: a Metal layer with two
drawables or without display sync, and whether macOS puts either straight on the display (capturing may prevent it, and
Metal's times were no shorter without).

## A recording's sound against its picture (27 December 2026)

A Debian 13 guest with 3D, `glxgears` drawing over a thousand times a second, a click a second through ALSA and a white
square painted when the card says it plays it (`scripts/bench/sync-guest.py`), recorded for ten minutes with
`record … --sound` and read with `scripts/bench/sync-film.py`. Load average 11 to 19.

600 clicks, 598 squares. Picture minus sound: median −2 ms, mean −0.3 ms, 90% between −20 and +20 ms, the furthest
−22 and +78 ms. Each minute's mean was between −5 and +6 ms, with no drift. The recording takes the screen 30 times a
second at most (26 here), so ±17 ms is its own step. Nothing was corrected.

## Against Apple's Virtualization.framework

The same disk, kernel, cores and memory, with `scripts/bench/vzrun.swift` (a 1280×720 virtio-gpu, which Apple offers
Linux guests in 2D only, so Mesa draws with its CPU: `llvmpipe`). Median of three rounds.

| Scene (frames a second) | notvm, GPU | Virtualization.framework, CPU |
|---|---|---|
| clear, synced | 2,710 | 5,288 |
| clear, free | 21,490 | 41,328 |
| 5,000 triangles, synced | 1,350 | 16 |
| 5,000 triangles, free | 10,280 | 52 |
| fragment shader, synced | 1,400 | 16 |
| fragment shader, free | 10,420 | 52 |
| 1 MiB texture upload, synced | 1,885 | 4,603 |
| 1 MiB texture upload, free | 5,090 | 20,429 |

Where there is nothing to draw, software wins: a clear or a texture upload on the CPU costs less than sending the work to
a GPU and waiting for it. Any scene that has real drawing runs 80 to 200 times faster on notvm's GPU path. The comparison
is for what each offers a Linux guest today, not of the two machines' CPU or disk speed, which are in the README.

## Not measured

- **UTM and Parallels.** Not run: no guest was set up under either, and nothing was downloaded. No figure for either is given.
- **glmark2 and vkmark on the Mac itself.** Neither has a macOS build (they need X11, Wayland, DRM or a Vulkan window
  system that macOS does not have), and Homebrew has no formula for either. There is no native figure, so no percentage
  of native. See the games section below for the one test that does have a native build.
- **Frames shown in a window.** Everything above and below is off screen or in a headless guest. The path that shows a
  frame (copy into an IOSurface, the window layer) was not timed, and neither was KDE Plasma's compositor.
- **Windows.** There is no 3D driver for it.
- The user's own Arch machine ("ethandadev") asks for a password that this harness does not have. It was not booted.

## Games and 3D benchmarks in the lab VM (16 December 2026)

What a Linux guest gets from each of the three graphics modes, with real programs rather than `egl_bench.py`. Everything
here ran in the Debian 13 lab VM ([lab-vm.md](lab-vm.md)), headless (no `--window`), against a VMM built from this
checkout (`./build.sh`, `NOTVM_BIN=target/release/notvm`).

**Machine.** M3 Max, macOS 26.6.2, 4 vCPUs, 4 GiB, a 1920x1200 guest display. Guest: Debian 13.8 arm64, kernel 6.12.121,
Mesa 25.0.7 for OpenGL (virgl and llvmpipe), Mesa 26.1.6 (backports) for Vulkan (Venus and lavapipe), LLVM 19.1.7.
glmark2 2023.01, vkmark 2025.01, SuperTuxKart 1.4, 0 A.D. 0.27.0. Host Vulkan: KosmicKrisp (Mesa 26.3.1), Vulkan 1.4.363.
Modes are `scripts/lab-vm.sh start --gpu | --3d | --vulkan` (llvmpipe; virgl, OpenGL 2.1 compat / ES 3.0; Venus Vulkan 1.4
plus the same virgl OpenGL).

**Method.** Each figure is the median of 3 runs (the three runs are shown). Every `--3d` and `--vulkan` run was made in a
freshly booted VM, because of the wedge described below; the `--gpu` runs were back to back in one boot. Run with
[scripts/bench/game-bench.sh](../scripts/bench/game-bench.sh) (`game-bench.sh <mode> <test> [runs] [outdir]`), summarised
by [game-summary.py](../scripts/bench/game-summary.py). While each run was going, [hostsample.py](../scripts/bench/hostsample.py)
sampled the Mac with `top -l 0 -s 2` (CPU of the VM process, and of `virgl_render_server` when there is one) and
`ioreg -c IOAccelerator` ("Device Utilization %"). Resolution is 1280x720 in every test.

| Test (commands in the guest) | `--gpu` (llvmpipe) | `--3d` (virgl) | `--vulkan` (Venus) |
|---|---|---|---|
| glmark2, GLX: `glmark2 -s 1280x720` (score) | 505 (503/506/505) | 1194 (1194/1193/1195) | 1192 (1 run) |
| glmark2, ES 2: `glmark2-es2 -s 1280x720` (score) | 394 (388/394/395) | 1191 (1191/1193/1188) | 1187 (1 run) |
| vkmark: `vkmark -s 1280x720 --present-mode mailbox` (score) | 493 (491/493/494), lavapipe | 506 (503/506/506), lavapipe | **947** (958/947/939), Venus |
| SuperTuxKart: see below (average FPS) | 88.95 (88.63/88.95/89.43) | 119.01 (119.01/119.02/119.01) | 118.85 (1 run) |
| 0 A.D. replay: see below (average FPS) | 7.03 (7.03/7.12/7.01) | 51.93 (50.17/52.81/51.93) | 52.47 (1 run, OpenGL path) |

Read the table like this:

- OpenGL is the same virgl path in `--3d` and `--vulkan`, so those two columns agree within noise (the "1 run" cells
  confirm this and were not repeated three times). virgl is **2.4x llvmpipe in glmark2 GLX and 3.0x in ES 2**, 1.34x
  in SuperTuxKart and 7.4x in 0 A.D.
- vkmark only uses the GPU in `--vulkan`. In `--gpu` and `--3d` the guest's only Vulkan device is lavapipe (a CPU
  renderer), which is why those two columns are alike. Venus gives **1.9x lavapipe**. (The earlier 714 in
  [graphics-plan.md](graphics-plan.md) was another image and another vkmark build.)
- SuperTuxKart in `--3d` and `--vulkan` stops at about 119 FPS. The Mac's own build of SuperTuxKart (below) stops at
  about 118 FPS too, so the cap is the 120 Hz screen or the game's own limit, not the guest; the figure says "as fast as the
  cap", not how much headroom there is. The table's run also had some draws dropped: virglrenderer logged
  `GL_ARB_uniform_buffer_object is not supported ... Dropping rendering due to missing shaders` on every run. That is
  fixed (see below); one run afterwards gave 118.4 FPS.

### Commands

- **SuperTuxKart**, 1.4 (Debian's package): `supertuxkart --profile-time=30 --screensize=1280x720 -w --track=lighthouse
  --numkarts=4 --seed=1 --no-start-screen`. The reported figure is the "Average FPS" line. Every run drew the same 4,205 frames.
- **0 A.D.** 0.27.0, no benchmark of its own that can be scripted, so this one replays a recorded game. The game was
  recorded headless with `pyrogenesis -mod=public -autostart="skirmishes/acropolis_bay_2p" -autostart-ai=1:petra
  -autostart-ai=2:petra -autostart-seed=1 -autostart-nonvisual` (60 s of wall time, 11,994 turns; the recording is
  [scripts/bench/0ad-replay](../scripts/bench/0ad-replay)). It is replayed in a window with `pyrogenesis -mod=public
  -mod=fpslog -replay-visual=<commands.txt> -conf=xres:1280 -conf=yres:720 -conf=windowed:true -conf=vsync:false`. The small
  mod [fpslog](../scripts/bench/0ad-fpslog) fast-forwards the simulation to 300 s of game time (rate 30), then counts
  frames for 40 s of wall time at normal speed, prints `FPSLOG RESULT ... average FPS` and exits. The figure is a mix of
  rendering and the simulation of two AIs, so it is partly CPU-bound.
- **glmark2 / vkmark**: the whole default suite, the "glmark2 Score" and "vkmark Score" lines. The display is X11
  (Xorg, `DISPLAY=:0`).

### Luanti, a block world

A Minecraft-like game, added later the same day: Luanti 5.10.0 with Minetest Game 5.8.0 from Debian 13
([scripts/bench/luanti-run.sh](../scripts/bench/luanti-run.sh): a new world, seed 12345, `v7` map generator, 1280x720,
view range 100, no vsync, the player held above the ground at noon). The frame rate is the mean of 40 one-second samples
of Mesa's HUD (`GALLIUM_HUD=fps`), taken after the world has loaded. 2 vCPUs, 4 GiB.

| | `--gpu` (llvmpipe) | `--3d` (virgl) |
|---|---|---|
| average FPS | 32.3 (1 run) | **353** (387, 349, 353) |
| OpenGL in the window title | 4.5 | 2.1 |

Both draw the same picture: of the game's window, 0.01% of pixels differ by more than a little (24 of 255) between a
screenshot of each. Neither the game's log nor notvm's had a shader or renderer error. Luanti has no Vulkan renderer, so
under `--vulkan` it would use the same virgl path, and was not run.

### Host load while the tests ran

Means over each run (the first sample dropped). "VM" is the CPU percentage of the notvm process tree (100% is one Mac
core), "render server" is `virgl_render_server`, which exists only in `--vulkan`, and "GPU" is the Mac's "Device
Utilization %" mean, with the highest sample in brackets. The GPU figure includes a few idle seconds around each run,
so a short, GPU-bound test reads lower than it was.

| Test | `--gpu`: VM / GPU | `--3d`: VM / GPU | `--vulkan`: VM / render server / GPU |
|---|---|---|---|
| glmark2 GLX | 334% / 0.2% | 120% / 27% (94) | 120% / 0% / 34% (93) |
| glmark2 ES 2 | 318% / 0.1% | 120% / 34% (93) | 121% / 0% / 40% |
| vkmark | 353% / 0.2% | 375% / 1.2% (lavapipe) | 108% / 29% / 66% (83) |
| SuperTuxKart | 357% / 0.2% | 107% / 2.5% | 103% / 0% / 0% |
| 0 A.D. | 347% / 0.1% | 76% / 16% | 78% / 0% / 19% |

llvmpipe uses all four virtual cores of the guest (about 3.3 to 3.6 of the Mac's cores) and none of the GPU. virgl
uses about one core and the GPU. Venus puts about 0.3 of a core into the render server, and 66% GPU utilisation in vkmark.

### Against the same Mac, natively

Only SuperTuxKart has a macOS build. The Homebrew cask is 1.5 (the guest has 1.4, so the track and the shaders are not
identical): the unpacked `SuperTuxKart-1.5-mac-signed.zip` (sha256 `c266acdb...3b303`, checked against the cask) with the same
options gave **118 FPS** (116.0, 118.0, 118.0; the same 4,205 frames; OpenGL 4.1 Metal). `--3d` at 119 FPS is
therefore "at native" - and so is any figure at the cap - but this test cannot tell a 2x slower guest from an equal one.
glmark2 and vkmark have no macOS build (see above) and a 0 A.D. replay needs the same version as the recording (the cask
is 0.28). No percentage of native is given for those.

### Problems found while measuring

- **`--3d` GPU wedge (fixed).** After a few launches of SuperTuxKart in one boot the game hung, and from then on every
  OpenGL client did. The guest kernel had logged `virtio_gpu virtio0: control:id 235 is not a head!`: it had broken
  its own control queue, and the `virtgpu_vq.c:373` warnings were what followed. `GuestRam::read` and `write` ended in
  `memcpy`, and Apple's moves two bytes one at a time, so the queue's 16-bit indices could be seen half written (a
  standalone test tore millions of 30 million stores, and about a thousand loads). They are now one access. The device
  also read the available ring's entry without the barrier after its index. Afterwards, 8 launches in one boot (2
  vCPUs) ran without a hang or a kernel error. The figures above were taken before the fix, one boot per run.
- **Uniform buffers in virgl (fixed).** Apple's compiler rejects `#extension GL_ARB_uniform_buffer_object`, though
  uniform blocks are core in the GLSL it compiles; the directive is now removed from virglrenderer's shaders.
- **Dark ground and missing kart bodies in SuperTuxKart (fixed, 16 December).** With `--3d` the track near the camera
  was a flat dark colour and the karts had wheels and drivers but no bodies; llvmpipe in the same VM drew both
  (`LIBGL_ALWAYS_SOFTWARE=1`, also with `MESA_GLES_VERSION_OVERRIDE=3.0`). Two faults in virglrenderer 1.3.0 on Apple's
  OpenGL, neither of which logged a shader or GL error:
  - Without `GL_ARB_copy_image`, copying a compressed texture always failed its size check (`Offset out of bound: 0`
    in the log). Mesa copies a texture's first level this way when it gives the texture more levels, so the largest
    mipmap, the one used for whatever is close, was empty (`patches/virglrenderer/0010`).
  - Integer vertex attributes (bone numbers) were declared `vec4` in the shader. Other drivers pass the bits through;
    Apple's does not (`patches/virglrenderer/0011`).
  The patches are in the library `scripts/build-virgl.sh` builds. **Homebrew's library still has both faults**, so an
  app built without that script, or a checkout run without `NOTVM_VIRGL_LIBRARY`, shows them. An app built earlier
  needs `build-virgl.sh` and `build-app.sh` run again. The `--3d` figures above were taken with both faults present,
  with less to draw than there should have been; one profile run afterwards averaged 117 FPS (the cap).
- **0 A.D.'s Vulkan backend on Venus failed (fixed, 16 December).** `-conf=rendererbackend:vulkan` stopped at `Failed to
  create VkBuffer: -2 (VK_ERROR_OUT_OF_DEVICE_MEMORY)`. The host was not out of memory: the guest was out of room in the
  adapter's 256 MiB blob window. KosmicKrisp has one memory type and it is host-visible, so the guest's driver gives
  allocations a place in that window, and 0 A.D.'s allocator takes blocks of up to 256 MiB. (A trace of the adapter
  showed blobs of 256, 128 and 100 MiB; the guest kernel then dropped the ones it had no room to map, and the driver's
  retries failed with `mem has been exported`.) The window is now 4 GiB, in a 64-bit PCIe aperture that exists only with
  Vulkan on, and 4 GiB also bounds the host memory a guest can hold in blobs. Three runs with the Vulkan backend (2
  vCPUs, 4 GiB, otherwise as above): **57.4 FPS** (57.3, 57.4, 57.8), drawing correctly, with the VM using 40% of a
  core and the render server 11%. One run of the OpenGL backend in the same boot gave 57.4 FPS with 87%. Both are close
  to 60, where the game itself seems to stop. The 0 A.D. row of the table is from before (4 vCPUs, OpenGL backend).
  A program that wants more than 4 GiB of Vulkan memory still got the same error, although `vulkaninfo` reported a heap
  of 28 GiB; since patch 0028 (27 December 2026) a machine of hardware revision 5 or
  later is told of 3.75 GiB, and a test that allocates blocks of 256 MiB maps 15 of them, which is all. A machine suspended with Vulkan on by an earlier notvm cannot be resumed by this one.
- 0 A.D. is set to `vsync:false`; SuperTuxKart runs in a window, with whatever the X server does.

## Heat: what an idle and a busy machine cost the Mac (16 December 2026)

M3 Max, the lab VM with 2 vCPUs, headless, notvm 0.7.0 (`build/notvm.app`). Processor time of the machine's process
(`ps -o time`), 100% being one core.

| Idle guest | CPU |
|---|---|
| console | 0.1-1.1% (0.09, 0.31 and 0.69 s in three minutes) |
| `--gpu`, desktop (Xorg, LightDM, Openbox) | 0.1-0.3% (0.05, 0.09 and 0.04 s in three half minutes) |

An idle processor costs nothing of note: with its in-kernel interrupt controller Hypervisor.framework answers the
guest's `WFI` itself (`sample` shows the vCPU threads in `VcpuStateManager::wait_for_interrupt`), so notvm's own short
sleeps on `WFI` are not reached and there was nothing to save there.

**The window** was not opened for these (no figure above includes it). One part of it was timed by itself: while the
guest draws into the framebuffer with no virtio-gpu driver (firmware, a console without `--gpu`, Windows), nothing says
when the picture changes, and the window copied and compared the whole screen 120 times a second. One such look at a
screen that has not changed (`cargo test --release -p notvm-core idle_poll -- --ignored --nocapture`, three runs):

| Screen | one look | at 120 a second (before) | at 15 a second (after, still for 3 s) |
|---|---|---|---|
| 1280x800 | 141-144 us | 1.7% | 0.2% |
| 1920x1080 | 285-302 us | 3.5% | 0.4% |
| 2560x1600 | 548-565 us | 6.7% | 0.8% |

The percentages are the time of one look times the rate, not a measurement of a running window, and leave out what the
window's own wake-ups cost. The rate is 120 a second while the picture moves or the user types or moves the mouse, 30
after 100 ms of stillness (a blinking cursor stays here) and 15 after 3 s, so a change the guest makes by itself after
a quiet spell can show up to 66 ms late.

**Under load**, sampled with `sample`, nothing in notvm stood out enough to change:

- Disk, `dd iflag=direct` of the disk: 3.5, 8.2 and 11.3 GB/s in 1 MiB reads (the first from a colder cache), 606,
  601 and 588 MB/s in 4 KiB reads. During the large reads the busy samples are `pread` and, about a third as many,
  the copy into guest memory.
- Network, 1 GB from the guest to the Mac over ssh: 3.2, 3.0 and 3.2 s, 4.9 s of processor time each. Most of the busy
  samples are the guest running (`hv_trap`); the NAT's own sending and copying are a small fraction. ssh's encryption in
  the guest bounds this, so it is not a measure of the NAT's limit.

## Disk and network input and output (17 December 2026)

Why the NVMe controller's commands now run on threads, and what the network did not need. M3 Max, macOS 26.6.2, the lab
VM ([lab-vm.md](lab-vm.md)) with **2 vCPUs** and 2 GiB, headless, a clone of its disk made with `cp -c` (and deleted
afterwards), the VMM built from this checkout. The tool is a small Python script in the guest (nothing was installed
anywhere: there was no `fio`): threads doing `O_DIRECT` reads and writes of 4 KiB or 1 MiB, so the guest's own cache is out
of the way and the Mac's is not. "Cold" is a file of the guest's disk that nothing had read since the clone was made (a
new clone for each run); "cached" is one the Mac's file cache already holds. Every pair below ran one after the other, on
fresh clones, two rounds, before (the commit before this change, with `--timings` counting) and after; both rounds are given.

**Where the time went (before).** `--timings` now also prints, for each device on the bus, the register accesses and the
time spent waiting for the device's lock and inside it (the NVMe disk and the other PCI devices share one lock). For a
guest run of the tests below, about 100 seconds on two vCPUs:

| NVMe registers | accesses | inside the device | waiting for its lock |
|---|---|---|---|
| before | 5.6 and 5.1 million | 42.5 and 40.4 s | 17.2 and 19.1 s |
| after | 7.0 and 7.3 million | 9.3 and 9.8 s | 5.3 and 5.3 s |

Before, a vCPU's trap for a doorbell was the whole command: the read or write of the Mac's file, the copy into guest
memory, and the flush. A flush (`F_BARRIERFSYNC`, with a median from 0.4 to 7.6 ms between runs) held the lock that every PCI
device's registers need, so the other vCPU stopped at its next access to any of them: the Intel card's registers waited
this way too (the card's PCI window spent 0.13 and 0.16 s in the card's code before, 0.008 s after, for about 28,000 accesses). And two queues took turns at the disk, so a
guest with many commands in flight could not use the Mac's drive, which reads 4 KiB blocks at 14,000 a second one at a time
and 100,000 a second at a depth of eight (measured with eight threads on the same file, outside the VM).

| Guest, 2 vCPUs | Before | After |
|---|---|---|
| Cold 4 KiB random reads, one at a time | 11.1k, 5.7k a second (p50 108, 145 us) | 9.7k, 10.4k a second (p50 115, 113 us) |
| Cold 4 KiB random reads, eight at a time | 28.2k, 8.2k a second | 95.6k, 94.9k a second |
| Cold 1 MiB reads, four at a time | 4.2, 2.9 GB/s | 6.2, 6.2 GB/s |
| Cached 4 KiB reads, one at a time | 114.9k, 109.1k a second (p50 8 us) | 122.1k, 120.8k a second (p50 8 us) |
| The same, while another thread writes 4 KiB with `O_DSYNC` | 10.7k, 7.8k a second (p99 651, 3,079 us) | 57.0k, 64.7k a second (p99 34, 75 us) |
| Cached 4 KiB reads, eight at a time | 159.6k, 108.1k a second | 158.2k, 156.4k a second |
| Cached 4 KiB writes, one at a time | 90.4k, 86.4k a second | 96.6k, 91.1k a second |
| Cached 4 KiB writes, eight at a time | 24.6k, 73.2k a second | 96.6k, 98.5k a second |
| Cached 1 MiB reads, four at a time | 8.6, 7.2 GB/s | 12.1, 22.0 GB/s |
| Cached 1 MiB writes, one at a time | 6.3, 7.0 GB/s | 10.0, 7.8 GB/s |
| 4 KiB writes each with `O_DSYNC`, one at a time | 921, 402 a second | 464, 796 a second |
| The same, four at a time | 2,191, 584 a second | 202, 1,861 a second |

The last two rows did not change beyond what the host does by itself: the median time of one barrier ranged from 0.4 ms to 7.6 ms
between runs, and the guest cannot go faster than its flushes. What changed is what a flush costs the
rest of the machine, in the fifth row: cached reads kept 57,000 to 65,000 a second, instead of falling to a tenth,
while a synchronous writer ran. Differences under about 20% are noise on this host, and the Mac's disk itself varied by a
factor of two to three from one run to the next: `dd` of 1 GiB cold went 6.5, 6.5, 1.9, 4.0 and 2.2 GB/s with the same
build. The comparison is only between pairs run one after the other.

**What it costs.** A read the Mac already has in memory takes 8 microseconds from the guest's `read` to its return. Handing
every command to a thread and waking it made that 16 (59,500 a second against 119,000), so a read or write of 16 KiB or
less is still done in the doorbell trap, if nothing is under way and the last such commands took under 20 microseconds;
a slow disk or a busy queue sends them to the threads. The threads have the class of a vCPU, not of a device's helper, since the work is what the vCPU did
in the trap, so `--cores` and the battery saver treat it alike (how much this matters was not measured; a CPU loop
took 3.4 times as long on the efficiency cores, see the roadmap).

**Network.** Not changed. A 4-second stream from the guest to a Python sink on the Mac (`--host-port`), and from a Python
source to the guest, two rounds:

| Adapter | Guest to the Mac | The Mac to the guest |
|---|---|---|
| Intel e1000 (the default) | 16.8, 8.4 Gbit/s | 12.3, 14.7 Gbit/s |
| `--nic usb` | 1.9, 2.3 Gbit/s | 2.1, 2.0 Gbit/s |

The Intel card's rate is that of a Python socket on each side, far above the links these guests are used on; its register
accesses were 2.55 million in a run of 16 s, with 4.1 s waiting for the lock (the card's own receive thread and two vCPUs)
and 6.0 s inside. There was no virtio-net device in notvm to measure then, and the card has one queue, as the real part does.

**What the guest was made to survive.** Each on a fresh clone, the final build, with four writers making files of 4 KiB
to 4 MiB, `fsync` after each (every fifth with `O_DSYNC`), recording a SHA-256 once the file was on the disk, while a
reader read `/usr`, and the guest trimming its disk (`fstrim`, 14.8 GiB):

- 4,276 files, checked before and after `systemctl reboot` in the guest: all matched; `e2fsck -fn` (the Mac's, read only,
  on the powered-off disk) found nothing.
- The machine's processes killed with `kill -9` 14 s into the writing (2,746 files recorded): after booting again, ext4
  replayed its journal, all 2,749 files matched, `e2fsck -fn` found nothing.
- `notvm ctl suspend` 12 s into the writing, then started again: the writers went on to the end, and all 7,512 files
  matched; fsck clean.
- A snapshot of the shut-down machine after the writes, a change, and `restore`: the change was gone and the 1,269 files
  matched. `notvm ctl ... fork` of the running machine in the middle of writing: the original finished (6,084 files
  matched) and the fork, started on the same options, resumed and finished (6,772 files matched); fsck of both clean.

Not tried then: a guest with more than two vCPUs, Windows, a disk that is not raw, and a real power cut of the Mac.

**`.ndisk`, and four vCPUs on one drive (27 December 2026).** An `.ndisk` took one thread at a time. It is now read by
all of the drive's threads at once, and written so where it already has room; a write that needs a new cluster, a
discard and a flush still wait for all. Encrypted disks take one thread at a time as before. M3 Max that was busy with
other work, a Linux guest with 4 vCPUs, a second disk of 4 GB with 2 GiB written first, processes reading and writing it
with `O_DIRECT` for 3 s each; medians of six rounds, before and after in turn:

| `.ndisk` | Processes | Before | After |
|---|---|---|---|
| Read 1 MiB in order | 1 | 6.7 GiB/s | 9.4 GiB/s |
| Read 1 MiB in order | 4 | 10.4 GiB/s | 21.9 GiB/s |
| Write 1 MiB in order, over data | 1 | 6.8 GiB/s | 9.2 GiB/s |
| Write 1 MiB in order, over data | 4 | 9.6 GiB/s | 14.6 GiB/s |
| Read 4 KiB at random | 1, 4, 16 | 127, 158, 158 thousand a second | 127, 149, 156 |
| Write 4 KiB at random | 1, 4, 16 | 110, 88, 90 thousand a second | 108, 85, 88 |

Random 4 KiB requests did not change beyond the spread of the rounds. Six times the machine was killed with `kill -9`
while six writers wrote and synced blocks of an `.ndisk`, new and old ones: every acknowledged write was there, and the
image opened.

A raw disk with 4 vCPUs gave 129, 155 and 159 thousand random reads a second with 1, 4 and 16 processes, and 111, 87 and
88 thousand writes. Sending every small command to a thread instead of doing it in the doorbell trap, tried in turn with
that over six rounds, was far slower except for the writes of 16 processes (104 thousand), so nothing was changed. More
than 4 vCPUs was not tried.

**What a write of part of a 4 KiB block costs (27 December 2026).** Before it writes one that does not begin or end on
a block of the Mac, a raw disk or an `.ndisk` now looks whether that block is a hole, so that a write that fails with
the disk full can be taken back. A guest does this with a partition that does not start on 4 KiB, or with journal
writes of 512 bytes. Measured on the Mac, in the release build, over data that is there, 512 bytes past a block
boundary; medians of six rounds, in turn, with the Mac busy with other work (load about 15), thousands a second:

| Size, threads | Plain write | Now |
|---|---|---|
| 1 MiB, 1 | 15.6 | 13.5 |
| 1 MiB, 4 | 38 | 32 |
| 4 KiB, 1 | 413 | 234 |
| 4 KiB, 4 | 588 | 148 |
| 512 B, 1 | 536 | 314 |
| 512 B, 4 | 499 | 240 |

No guest was measured for this.

**Drives after 1.2.0 (27 December 2026).** Commands that several processors carry out at once, data straight to and
from guest memory, and an `.ndisk` that is used while it is flushed and that takes new clusters side by side. Lab VM
with 4 vCPUs and 4 GiB, a second disk of 4 GB written in full first, 1.2.0 and the new program in turn, a new start
each time, medians of three rounds. The Mac was busy with other work (load 7 to 12), and single runs were far off on both sides.
There was no `fio`: a small program of our own with `O_DIRECT` and `io_uring` did the same. Much of it is the Mac's file
cache, not its drive.

| | `.img`, 1.2.0 | `.img`, now | `.ndisk`, 1.2.0 | `.ndisk`, now |
|---|---|---|---|---|
| Read 1 MiB in order, 16 at a time, GB/s | 32.7 | 44.5 | 3.3 | 48.2 |
| Write the same, GB/s | 30.9 | 38.2 | 18.8 | 38.7 |
| The first write of the whole disk, GB/s | not comparable | not comparable | 4.3 | 11.5 |
| Read 4 KiB anywhere, 32 at a time, thousands a second | 210 | 199 | 202 | 189 |
| Write the same | 156 | 157 | 164 | 164 |
| Read 4 KiB, 4 processes with one each | 126 | 138 | 102 | 164 |
| Write the same | 71 | 104 | 63 | 145 |
| Read 4 KiB, one at a time, beside writes and flushes | 46 | 102 | 5.2 | 100 |

One process alone with one 4 KiB command at a time gained nothing. Each part was also switched off by itself: all were
worth keeping. Going straight to guest memory shows least in the speed, but took 14 to 17% less processor time for each
GB in order on an `.img`, and 31 to 53% less on an `.ndisk`.

## Against the Mac itself (12 December 2026)

On battery, the same programs built with clang on both sides. An early build, before 0.3.0, on the M3 Max; not measured
again since.

| | Mac | notvm | |
|---|---|---|---|
| Integer, one core | 407 million/s | 405 million/s | 99% |
| Integer, four cores | 1,601 million/s | 1,588 million/s | 99% |
| Floating point, one core | 27.1 GFLOPS | 26.3 GFLOPS | 97% |
| Memory copy | 52 GB/s | 48 GB/s | 92% |
| Memory latency, random | 112 ns | 152 ns | 74% |
| GPU compute (Vulkan) | 6,742 GFLOPS | 6,523 GFLOPS | 97% |
| GPU memory copy | 124 GB/s | 118 GB/s | 95% |
| GPU round trips, empty work | 12,300 /s | 5,600 /s | 46% |

The network between the Mac and a machine ran at about 1.8 GB/s down and 1.7 GB/s up.

These, and the README's table against Apple's Virtualization.framework, come from `run.py`, `host.py` and `net.py` in
[scripts/bench](../scripts/bench).

## The app's own KosmicKrisp (27 December 2026)

The app went from Homebrew's KosmicKrisp (Mesa 26.3.1) to our build (26.3.2 with
[patches/mesa-kosmickrisp](../patches/mesa-kosmickrisp/), `scripts/build-kosmickrisp.sh`). Two ad-hoc signed apps were
built from one checkout, differing in the driver alone, and the `notvm` in each ran the Debian 13 lab VM headless with
`--vulkan` (4 vCPUs, 4 GiB, guest Mesa 26.1.6 Venus, M3 Max). Boots alternated, two for each driver, with three runs of
each test in a boot, so each figure is the median of six (with the lowest and highest). The Mac was shared, at a load
average of 6 to 10. A third pair of boots, at a load of 40 to 66, was thrown out.

| | Homebrew's 26.3.1 (before) | ours (after) |
|---|---|---|
| `vkmark -s 1280x720 --present-mode mailbox` (score) | 1272 (1170 to 1434) | 1359 (1313 to 1422) |
| `vkcube --present_mode 1 --c 3000` (frames a second, start included) | 843 (802 to 852) | 813 (778 to 853) |
| The disk image to download (bytes) | 26,460,536 | 26,639,836 (**+179,300**, 0.7%) |
| The app on disk (KB, `du -sk`) | 63,440 | 63,360 |

Neither speed differs by more than the runs do among themselves. What a guest gains is features: its Venus device now
reports `geometryShader`, `fillModeNonSolid` and custom border colours, all missing before. The driver itself is 0.6 MB
larger than Homebrew's, and the app no longer carries the eight X11 libraries that Homebrew's loads. The image would
differ a little from these figures when signed with a Developer ID and built with another Xcode.

The OpenGL rows of the tables above go through virglrenderer and not through this driver, and were not run again.
