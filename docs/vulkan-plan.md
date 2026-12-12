# Vulkan in the guest: plan

Status: **in progress**. Steps 1 and 2 pass (see Results).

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
  `scripts/build-virgl.sh`). It offers a 160-byte Venus capability set and creates a context.
- **Step 2.** With `HV_IPA_GRANULE_4KB` a guest reads and writes shared memory mapped at a 4 KiB boundary; the
  default 16 KiB granule refuses that mapping. On KosmicKrisp, `VK_EXT_external_memory_host` imports shared memory
  (16 KiB aligned) and what the GPU writes there is visible through a second mapping.
- **Importing does not work for images.** KosmicKrisp has one memory type, so every Vulkan allocation would be
  imported, and clearing a tiled image bound to imported memory crashes Metal's shader compiler. The same image in
  ordinary memory is fine.
- **What works instead.** Let the driver allocate as usual. A `vkMapMemory` pointer turns into a Mach memory entry
  (`mach_make_memory_entry_64`), which maps a second time, coherent both ways, and into a 4 KiB-granule VM. So the
  render server sends notvm the entry (a Mach port, over a port notvm gives it at spawn), not a file descriptor.

## Approaches

| | Good | Bad |
|---|---|---|
| **A. virglrenderer built from source**, Venus and render server, on KosmicKrisp | upstream code; Vulkan runs in its own process, which can be sandboxed; OpenGL path unchanged | macOS patches to carry; a second program to bundle and sign |
| B. virglrs as a Rust crate | one language, no C build | young, one project; changes the working OpenGL path too |
| C. Stay on Homebrew's build | nothing to build | does not work |

**Recommended: A**, with KosmicKrisp (it needs macOS 26, which the app already requires).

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

- **Security.** The guest's commands reach a much larger body of host code than today. It stays opt-in, and the render
  server should be sandboxed before it is ever on by default.
- **Patches.** Carrying macOS patches means redoing them at each virglrenderer release.
- **Unknown speed.** Nothing here has been measured with Venus. Compare `vkmark` and glmark2 through Zink against
  today's 1974 before calling it faster.
- The guest needs Mesa's Venus driver installed (on Arch, `vulkan-virtio`); kernel 5.16 or newer.
