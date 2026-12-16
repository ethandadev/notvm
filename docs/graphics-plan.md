# Graphics: the plan

The goal is in the [roadmap](../ROADMAP.md#to-do-first-graphics-that-are-good-not-experimental). This is the order to
get there in, from what was found in December 2026. Step 1 is done, step 2 is under way, and the Windows steps have
not started. What reading UTM's driver showed about steps 3 to 8 is in [windows-3d.md](windows-3d.md).

## What exists already

- **UTM's Windows drivers.** UTM, which runs on the same Macs, has published a Windows display driver for virtio-gpu
  with 3D (utmapp/viogpu-wddm, BSD licence, built for ARM64). With it come a Direct3D 11 driver (Triton), Vulkan
  through Venus, and Direct3D 9 through Microsoft's D3D9On12. The guest sends Direct3D calls to the host over a
  protocol called Neptune, and the host draws them with DXMT (Direct3D 11 to Metal) or Apple's D3DMetal. It is
  experimental. The package in release v0.6 is signed by Microsoft (attestation signing), not test-signed
  ([windows-3d.md](windows-3d.md#signing-test-mode-and-stealth)).
- **Parallels** says it does Direct3D 11.1 and OpenGL 4.3, and no Direct3D 12.
- notvm's virtio-gpu already speaks Venus to Linux.

## Where Linux stood (13 December 2026)

Later figures, from another image, are in [benchmarks.md](benchmarks.md).

Arch Linux ARM, Mesa 26.3, M3 Max, 1280×720 off screen, desktop stopped:

| Test | Score | Errors |
| --- | --- | --- |
| `glmark2-drm --off-screen -s 1280x720` (OpenGL, virgl) | 628 | none |
| `vkmark --winsys headless -s 1280x720` (Vulkan, Venus; needs `NOTVM_VULKAN=1`) | 714 | none |

Both work. Simple scenes all stop at 700 to 800 frames a second, about 1.3 ms a frame, whatever they draw, because
both benchmarks wait for each frame to finish before drawing the next. Timing it inside notvm: the Mac takes about
1.2 ms from a frame's commands to its completion, and the guest about 0.1 ms to send the next one. Most of that is
Metal itself: a plain Mac program that clears a 1280×720 picture and waits for it takes 0.4 ms typically and up to
1.6 to 1.9 ms for the slowest tenth. Checking for completion five times as often, and waking idle virtual CPUs sooner,
changed nothing. This limits only programs that wait for every frame; at 60 or 120 frames a second it is under a tenth
of each frame's time. `glmark2` and `vkmark` come
from `pacman -S glmark2 vkmark vulkan-virtio`.

Under load, in KDE Plasma on Wayland with `eglgears_wayland` running (OpenGL through virgl): 21 resizes between
1024×768 and 2560×1600, then suspend and resume, then ten more minutes. The compositor and the program kept running
throughout, still drawing after the resume, with no crash dumps and no GPU errors in the guest's log. The only message
from the Mac's side was virglrenderer's usual warning about robustness.

## The order

1. **Measure Linux** (done, above). A fixed set of tests (a desktop, a browser, a game, `vkmark`, `glmark2`) run on each change, with
   crashes and wrong pictures written down. "Little to no bugs" needs a number to start from.
2. **Fix Linux 3D until it can be on by default**: OpenGL and Vulkan, suspend and resume, resizing, hours of use.
3. **Windows Vulkan**: Venus to Windows, with UTM's guest driver. notvm has Venus already, so this is the shortest
   step into Windows.
4. **Windows Direct3D 11**: Neptune on the host, drawing with DXMT. Apple's D3DMetal may not be shipped with an app
   and runs only under Rosetta, so it would be something the user installs themselves.
5. **Windows OpenGL**: probably through Microsoft's OpenGL-on-Direct3D-12 layer once 12 works, or Mesa; to be found
   out.
6. **Windows Direct3D 12**: UTM reports level 12_1 through D3DMetal in a beta; unconfirmed. This would be one better
   than Parallels.
7. **Signing.** Windows loads a third-party display driver without test mode only if Microsoft has signed it. UTM's
   v0.6 package is signed so, and needs no test mode. A driver changed or built here would need test mode, or an EV
   code-signing certificate (some hundreds of dollars a year) and a Hardware Dev Center account, meant for companies.
8. **Hiding.** A fast GPU here is a virtual device that says so. A hidden machine gets it only when asked for
   ([stealth.md](stealth.md#stealth-with-3d)); no disguise that costs little speed has been found.
