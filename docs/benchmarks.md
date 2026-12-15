# Graphics benchmarks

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

- **UTM and Parallels.** Not installed here for this test, and nothing was downloaded. No figure for either is given.
  (Parallels Desktop is installed on this Mac but was not driven: its graphics need a guest tools installation.)
- **glmark2, vkmark, vkcube, vulkaninfo** in this image: none is installed, and installing them downloads packages. The
  scores in [graphics-plan.md](graphics-plan.md) (glmark2 628, vkmark 714 off screen, December 13) and in the README were
  measured earlier on another image and are not repeated here. The Vulkan path was not run for this change at all.
- **3D games.** None is installed in a guest image, and nothing was fetched. `egl_bench.py` stands in, and says nothing
  about a game's shaders or textures.
- **Frames shown in a window.** Everything above is off screen. The path that shows a frame (copy into an IOSurface, the
  window layer) was not timed, and neither was KDE Plasma's compositor.
- **Windows.** There is no 3D driver for it.
- The user's own Arch machine ("ethandadev") asks for a password that this harness does not have. It was not booted.
