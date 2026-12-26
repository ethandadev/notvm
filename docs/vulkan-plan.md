# Vulkan in the guest: plan

Status: **works, experimental, off by default**. Steps 1 to 6 pass, 6 without a test on a second Mac. The first
sections record what was found on the way; how frames reach the compositor changed after step 5 (see
[Frames without a copy in the guest](#frames-without-a-copy-in-the-guest)).

## Goal

A Linux guest runs Vulkan programs on the Mac's GPU: `vulkaninfo` names the Apple GPU, `vkmark` runs, and software
that needs a newer API than OpenGL ES 3.0 starts. Not goals: Windows (no guest driver), making the adapter look like
a real graphics card (the guest's driver finds it by its virtio ID), or a faster per-frame round trip (that floor is
macOS's, see the README).

## What exists

The guest side is ready-made: Mesa's Venus driver sends Vulkan calls over virtio-gpu, and virglrenderer on the Mac
replays them on a Vulkan driver over Metal. notvm already runs virglrenderer for OpenGL.

Checked on this Mac (M3 Max, macOS 26):

- Homebrew's virglrenderer 1.3.0 **cannot run Venus**. It was built without the render server; with `VENUS | NO_VIRGL`
  it starts but offers an empty Venus capability set, and asking for the render server fails.
- KosmicKrisp (Mesa's Vulkan driver over Metal) and MoltenVK are both already installed by Homebrew.
- The macOS 26 SDK can give a virtual machine 4 KiB stage-2 pages (`hv_vm_config_set_ipa_granule`). Not tried.

Reported by others, not checked here:

- Venus works on a Mac with KosmicKrisp: [a Homebrew tap](https://github.com/startergo/homebrew-virglrenderer) patches
  virglrenderer and uses its render server; [virglrs](https://github.com/liminavm/virglrs) is a Rust rewrite used in
  process; [vzgpu](https://github.com/Quiet-Wolfe/vzgpu) runs an older virglrenderer. All are MIT.
- Mappings of GPU memory into a guest with 4 KiB pages fail where the host insists on 16 KiB
  ([krunkit issue 114](https://github.com/libkrun/krunkit/issues/114)).

## Results

- **Step 1.** virglrenderer 1.3.0 builds with Venus after five small patches (`patches/virglrenderer/`,
  `scripts/build-virgl.sh`; more have been added since). It offers a 160-byte Venus capability set and creates a context.
- **Step 2.** With `HV_IPA_GRANULE_4KB` a guest reads and writes shared memory mapped at a 4 KiB boundary; the
  default 16 KiB granule refuses that mapping. On KosmicKrisp, `VK_EXT_external_memory_host` imports shared memory
  (16 KiB aligned) and what the GPU writes there is visible through a second mapping.
- **Importing does not work for images.** KosmicKrisp has one memory type, so every Vulkan allocation would be
  imported, and clearing a tiled image bound to imported memory crashes Metal's shader compiler. The same image in
  ordinary memory is fine.
- **What works instead.** Let the driver allocate as usual. A `vkMapMemory` pointer turns into a Mach memory entry
  (`mach_make_memory_entry_64`), which maps a second time, coherent both ways, and into a 4 KiB-granule VM. So the
  render server sends notvm the entry (a Mach port, over a port notvm gives it at spawn), not a file descriptor.

- **Steps 3 and 4.** In an Arch guest with `vulkan-virtio`, `vulkaninfo` reports
  `Virtio-GPU Venus (Apple M3 Max)`, Vulkan 1.4. `vkmark` runs (headless `vertex` 1,694 frames a second; in a window on
  Plasma, 1,353 to 1,369). One bug on the way: once the guest creates contexts with a type, an OpenGL error left over
  from reading the capability sets was blamed on KWin's first commands. It is cleared before a context is created.
- **Step 5.** `vkcube` ran 300 frames and is drawn, animating, in a window on the Plasma desktop. **At this step the
  frames were copied by the CPU:** the guest handed them to the compositor as `wl_shm` buffers. On one scene (`vkmark` `vertex`)
  a window against no window is 1,396 against 1,701 frames a second at 800×600, and 799 against 1,560 at 1920×1200,
  about 0.6 ms a frame there.
- **Step 6.** A test (ignored by default, as it needs the renderer) sends 20,000 random blob and context commands. The
  app carries the renderer, its process, the loader and KosmicKrisp with their licences, has a per-machine Vulkan
  switch, and was notarized. Run from the app's copy, no process loaded a library from outside it. The render server runs in a
  sandbox: macOS reports it cannot read the user's files, use the network, run a program or reach the pasteboard.
  In the app it cannot read Homebrew or `/usr/local` either, and `vkmark` still runs. Standing in for a Mac without Homebrew:
  the app's `notvm` also ran OpenGL with Homebrew, `/usr/local` and the checkout's renderer blocked from outside. **Not
  done:** a run on a second Mac that never had Homebrew.
- **OpenGL does not gain from this.** Zink (OpenGL on Vulkan) in the guest offers compatibility 2.1 and ES 2.0 on the
  GPU, and was slower than virgl (glmark2 `terrain` 16 against 116 frames a second). KosmicKrisp has no geometry
  shaders, which is the likely reason it stops there. Turning Vulkan on does not slow virgl.

## The memory window

Blobs are mapped into the second BAR of the adapter. It was 256 MiB, which games exceed (0 A.D. did); it is 4 GiB,
above 4 GiB of guest physical address space (`PCIE_MMIO64_BASE` in `boot.rs`, and the DSDT). 4 GiB is also the most
host memory a guest can hold in blobs. Allocations a program never maps do not pass through notvm and are not bounded
by it.

## Frames without a copy in the guest

The guest's driver shares a frame with its compositor only if the renderer offers `VK_EXT_external_memory_dma_buf`.
The Metal drivers have no such thing, so the renderer offers the name to the guest and keeps it from the driver
(`patches/virglrenderer/0008`). Memory already reaches notvm as Mach memory entries, so notvm hands those pages to
virglrenderer, whose OpenGL side fills the compositor's texture straight from them (`0009`). The guest's copies are
gone. Since 1.0.0 the processor's upload is gone too: an IOSurface is laid over those pages and the GPU copies from it
into the texture ([benchmarks.md](benchmarks.md) has the numbers and the cases that still upload).

## Approaches

| | Good | Bad |
|---|---|---|
| **A. virglrenderer built from source**, Venus and render server, on KosmicKrisp | upstream code; Vulkan runs in its own process, which can be sandboxed; OpenGL path unchanged | macOS patches to carry; a second program to bundle and sign |
| B. virglrs as a Rust crate | one language, no C build | young, one project; changes the working OpenGL path too |
| C. Stay on Homebrew's build | nothing to build | does not work |

**Chosen: A**, with KosmicKrisp (it needs macOS 26, which the app already requires).

## Steps

Each step ends in something that can be checked. Steps 1 and 2 decide whether to go on at all.

1. **Renderer spike.** Build virglrenderer 1.3.0 with Venus, applying as few patches as will do. *Check:* a small
   program gets a non-empty Venus capability set and a context.
2. **Memory spike.** Map memory allocated by the host Vulkan driver into a test guest, once with 4 KiB stage-2 pages
   and once rounded to 16 KiB. *Check:* the guest reads what the Mac wrote, and back.
3. **Blob resources** in our virtio-gpu: the feature bits for blobs and context types, the host-visible memory window
   (a virtio shared memory region), map and unmap. *Check:* device tests, and the guest kernel reports the features.
4. **Venus contexts**: the capability set, per-context fences, the render server's life and death. *Check:*
   `vulkaninfo` names the Apple GPU.
5. **Showing Vulkan frames**: scanout from a blob resource, without copying through the CPU. *Check:* `vkcube` on the
   Plasma desktop.
6. **Robustness and packaging**: fuzz the new commands, bundle and sign the renderer and driver, licences, an app
   toggle. *Check:* a notarized build runs `vkmark` on a Mac without Homebrew.

## Risks

- **Security.** The guest's commands reach a much larger body of host code than without 3D. It stays opt-in. The render
  server runs in a sandbox; OpenGL does not.
- **Patches.** Carrying macOS patches means redoing them at each virglrenderer release.
- **Speed.** Measured figures are in [benchmarks.md](benchmarks.md).
- The guest needs Mesa's Venus driver installed (on Arch, `vulkan-virtio`); kernel 5.16 or newer.
