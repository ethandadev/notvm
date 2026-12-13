# Graphics: the plan

The goal is in the [roadmap](../ROADMAP.md#to-do-first-graphics-that-are-good-not-experimental). This is the order to
get there in, from what was found in December 2026. Step 1 is done; the rest is not started.

## What exists already

- **UTM's Windows drivers.** UTM, which runs on the same Macs, has published a Windows display driver for virtio-gpu
  with 3D (utmapp/viogpu-wddm, BSD licence, built for ARM64). With it come a Direct3D 11 driver (Triton), Vulkan
  through Venus, and Direct3D 9 through Microsoft's D3D9On12. The guest sends Direct3D calls to the host over a
  protocol called Neptune, and the host draws them with DXMT (Direct3D 11 to Metal) or Apple's D3DMetal. It is
  experimental, and its drivers are test-signed.
- **Parallels** says it does Direct3D 11.1 and OpenGL 4.3, and no Direct3D 12.
- notvm's virtio-gpu already speaks Venus to Linux.

## Where Linux stands (13 December 2026)

Arch Linux ARM, Mesa 26.3, M3 Max, 1280×720 off screen, desktop stopped:

| Test | Score | Errors |
| --- | --- | --- |
| `glmark2-drm --off-screen -s 1280x720` (OpenGL, virgl) | 628 | none |
| `vkmark --winsys headless -s 1280x720` (Vulkan, Venus; needs `NOTVM_VULKAN=1`) | 714 | none |

Both work. But simple scenes all stop at 700 to 800 frames a second, about 1.3 ms a frame, whatever they draw: a fixed
cost per frame, not the GPU. Checking fences five times as often changed nothing, so the cost is elsewhere (the trip
from the guest's command to the Mac's GPU and back). Finding it is the first job of step 2. `glmark2` and `vkmark` come
from `pacman -S glmark2 vkmark vulkan-virtio`.

## The order

1. **Measure Linux** (done, above). A fixed set of tests (a desktop, a browser, a game, `vkmark`, `glmark2`) run on each change, with
   crashes and wrong pictures written down. "Little to no bugs" needs a number to start from.
2. **Fix Linux 3D until it can be on by default**: OpenGL and Vulkan, suspend and resume, resizing, hours of use.
3. **Windows Vulkan**: Venus to Windows, with UTM's guest driver, once its licence and the way it is signed are
   checked. notvm has Venus already, so this is the shortest step into Windows.
4. **Windows Direct3D 11**: Neptune on the host, drawing with DXMT. Apple's D3DMetal may not be shipped with an app
   and runs only under Rosetta, so it would be something the user installs themselves.
5. **Windows OpenGL**: probably through Microsoft's OpenGL-on-Direct3D-12 layer once 12 works, or Mesa; to be found
   out.
6. **Windows Direct3D 12**: UTM reports level 12_1 through D3DMetal in a beta; unconfirmed. This would be one better
   than Parallels.
7. **Signing.** Windows loads a third-party display driver without test mode only if Microsoft has signed it. That
   needs an EV code-signing certificate (some hundreds of dollars a year) and a Hardware Dev Center account, meant for
   companies. Until then, Windows 3D needs test mode, which a hidden machine should not have.
8. **Hiding.** A fast GPU here is a virtual device that says so. Keep it off for hidden machines unless a disguise is
   found that costs little speed.
