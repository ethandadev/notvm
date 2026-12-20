# OpenGL past 4.1 in a Linux guest (spike, 19 December 2026)

The question: can a guest get storage buffers (SSBOs) and compute shaders in OpenGL, so that Blender 4 runs on the GPU
and Wine's wined3d gets past Direct3D feature level 9_3? Today the guest's OpenGL is virgl on macOS's own OpenGL 4.1,
which has geometry and tessellation shaders but no SSBOs and no compute ([compatibility.md](compatibility.md)).

Short answer:

- **ANGLE on Metal does not help.** It gives OpenGL ES 3.0, with no SSBOs, the same ceiling as macOS's OpenGL.
- **ANGLE on Vulkan (KosmicKrisp) gives ES 3.1, with 64 SSBO bindings and compute, but no geometry or tessellation
  shaders.** virglrenderer only gives a guest GLSL 4.x when the host has geometry and tessellation shaders, so virgl on
  it would trade the guest's OpenGL 4.1 for less. Not worth building.
- **Zink in the guest, over Venus, already works, with no host change.** Mesa 26.1's Zink with
  `MESA_GL_VERSION_OVERRIDE=4.3` gives a 4.3 core context on the Mac's GPU. Blender 4.3 opens on it (the OpenGL backend
  reports `zink Vulkan 1.4 (Virtio-GPU Venus (Apple M3 Max) (MESA_KOSMICKRISP))`), and Workbench and EEVEE render the
  default scene correctly. The interactive viewport works too: Solid, Material Preview (EEVEE) and Wireframe draw the cube.
  Solid with X-ray aborts, on the selected object's outline (an adjacency primitive that Metal lacks), not on a geometry
  shader; with "Outline Selected" off it works.
- The one thing that would fix all of this properly is **geometry shaders in KosmicKrisp** (Metal has none, so they would
  be emulated, as Apple's OpenGL and Asahi's driver do). They would unlock DXVK, ANGLE's ES 3.2 (and with it virgl's GLSL
  4.30), and Zink's real OpenGL 4.x.

## ANGLE: what each backend offers

Measured on the Mac (M3 Max, macOS 26.6.2) with a small EGL program that loads an installed app's ANGLE (Steam's
Chromium Embedded Framework, ANGLE 2.1.23105). It asks for ES 3.2, then 3.1, then 3.0 on a pbuffer, and reads the limits:

| ANGLE backend | Version | SSBO bindings | Compute | Geometry / tessellation |
|---|---|---|---|---|
| Metal | ES 3.0 | none | no | no |
| OpenGL (macOS's 4.1) | ES 3.0 | none | no | no |
| Vulkan on MoltenVK | ES 3.1 | 64 | 1024 invocations | no |
| Vulkan on KosmicKrisp 26.3.1 | ES 3.1 | 64 | 1024 invocations | no |

ANGLE's ES 3.2 needs Vulkan's `geometryShader`, which neither Vulkan driver has.

## Why virgl on ANGLE would be a step back

virglrenderer works out the guest's GLSL level in `vrend_fill_caps_glsl_version` (`src/vrend/vrend_renderer.c`). On an
ES 3.1 host it starts at 310. It only goes to 400, 410 and 430 (the level that turns on compute for desktop GL) when the
host has `feat_tessellation`, `feat_geometry_shader` and `feat_gpu_shader5`. An ES 3.1 host without geometry shaders
stops at 310, below the GLSL 4.10 the guest has now. On top of that, it would mean:

- building ANGLE (a Chromium-style build; an installed app's copy cannot be shipped)
- patching libepoxy to load ANGLE's EGL and GLES on macOS
- moving notvm's context code (`crates/notvm-devices/src/virgl.rs`) from CGL to EGL
- replacing the IOSurface presentation path

That is weeks of work for a worse result, so it was not prototyped.

## Zink over Venus

Zink is Mesa's OpenGL on Vulkan. In the guest it runs on Venus, so its Vulkan calls go to KosmicKrisp on the Mac like any
other Vulkan program's. Measured in the lab VM ([lab-vm.md](lab-vm.md), `--vulkan --cpus 2 --mem 4096`):

- Debian 13's Mesa 25.0 Zink: OpenGL 2.1 only. It wants `fillModeNonSolid` and `VK_EXT_custom_border_color`.
- Mesa 26.1.6 (trixie-backports) Zink: still 2.1, now short only `VK_EXT_custom_border_color`. KosmicKrisp does not have
  it (Metal's border colours are fixed), so Venus cannot pass it on. Zink still exposes `GL_ARB_shader_storage_buffer_object`
  and `GL_ARB_compute_shader`.
- With `MESA_GL_VERSION_OVERRIDE=4.3 MESA_GLSL_VERSION_OVERRIDE=430`: `glxinfo -B` shows "Max core profile version:
  4.3". Blender 4.3.2 opens on the GPU.

Blender, default scene, frame 1, 1920x1080:

| Engine | Zink on Venus (Mac's GPU) | llvmpipe (guest CPU, 2 vCPUs) |
|---|---|---|
| Workbench | 2.6 s, correct | not run |
| EEVEE (64 samples) | about 12 s, correct | 30.5 s, correct |

The override makes Zink claim a version whose full rules it cannot keep: custom border colours, wireframe fill and
anything else it would have checked for. Programs that use those may draw wrongly. So this is a recipe to try, not a
default.

The interactive viewport (Blender 4.3.2, with the splash screen dismissed, switching the shading from a script): Solid
and Material Preview (EEVEE) draw the cube. An earlier note here said Wireframe and X-ray crash Blender because they
compile a geometry shader variant. Measured again on 20 December 2026, that was wrong in two ways:

- **Wireframe works**, and so does Wireframe with X-ray (the cube's edges are drawn, with and without X-ray).
- **Solid with X-ray aborts, but not for want of a geometry shader.** Blender dies in `abort()` inside Venus, because the
  Mac's GPU queue reports device lost (`vkQueueSubmit resulted in CS error`, `vkDeviceWaitIdle failed(-4)` in the render
  server's log). Starting the machine with `MTL_DEBUG_LAYER=1` shows why: Metal's validation says "Draw Indexed
  Primitives Indirect Validation: primitiveType is not a valid MTLPrimitiveType". KosmicKrisp is given an indirect
  indexed draw with a primitive type that Metal does not have, which is a `*_WITH_ADJACENCY` topology (Metal has no
  adjacency primitives; Vulkan allows them only with `geometryShader`, but Zink does not check). The draw comes from the
  selected object's **outline**, which Blender draws in X-ray: with `overlay.show_outline_selected` off, or with all
  overlays off, Solid + X-ray draws the translucent cube correctly. Only the outline is lost.
- Not the cause: the `smoothLines` warning, `GL_INVALID_ENUM` from `glDisable(GL_RASTERIZER_DISCARD)` (harmless, Zink has
  no transform feedback here), or `ZINK_DEBUG=norp,nobgc,compact,nodynamic,noopt` and
  `--debug-gpu-force-workarounds` (all still abort). Workbench's own X-ray (a render with `show_xray`) works.

Blender also segfaulted once when quitting.

Blender's own Vulkan backend (`blender --gpu-backend vulkan`) does not help: 4.3 refuses Venus ("Missing features are
[geometry shaders]") and falls back to llvmpipe. There is no newer Blender for arm64 Linux from Blender's own site, and
Debian 13 has only 4.3.2; the host cannot offer `geometryShader` either (KosmicKrisp 26.3.1 and MoltenVK both lack it).

**Fixed in a patched Zink (opt-in).** The Vulkan validation layer (`VK_INSTANCE_LAYERS=VK_LAYER_KHRONOS_validation`)
names the draw: `VK_PRIMITIVE_TOPOLOGY_LINE_LIST_WITH_ADJACENCY and geometryShader feature was not enabled`
(VUID-VkPipelineInputAssemblyStateCreateInfo-topology-00429). The pipeline has only a vertex and a fragment stage: Blender
links a geometry shader for the outline (it picks it because the context says 4.3), but Mesa drops a geometry shader the
driver cannot run, so what reaches Vulkan is an adjacency draw with no geometry shader. OpenGL draws that as the base
primitive. [patches/mesa-zink](../patches/mesa-zink/) makes Zink (Mesa 26.1.6) leave the adjacency modes out of
`supported_prim_modes` when `geometryShader` is missing, and teaches `util/indices` to turn them into lines or triangles
without the adjacency vertices (also for indirect draws). Build it in the guest with
[scripts/build-zink-guest.sh](../scripts/build-zink-guest.sh) (about 40 minutes on 2 vCPUs, into `~/m261z`, nothing
system-wide). A test that draws all four adjacency modes with `glDrawArrays`, `glDrawElements` and
`glDrawElementsIndirect` against the same base primitives is pixel-identical
([adjacency-test.c](../patches/mesa-zink/adjacency-test.c)). With it, Blender Solid + X-ray + Outline Selected no longer
aborts. **But the outline is wrong:** the silhouette test lives in the geometry shader that is dropped, so every edge of
the selected object is drawn in the outline colour (the cube shows its triangle diagonals). Without a geometry shader that
cannot be better; a right outline needs geometry shaders emulated, or KosmicKrisp support. Turning off Overlays >
"Outline Selected" still gives the cleanest picture. Not re-checked after the patch (the guest hung before the screenshots):
Wireframe and Material Preview launch and stay alive; glmark2 `build` and `shading` run (14 and 17 FPS).

### How to try it

In a Debian 13 guest with `notvm` 3D on (`--vulkan`), without replacing the system's Mesa:

```sh
mkdir -p ~/m261/deb && cd ~/m261/deb
apt-get download -t trixie-backports libgl1-mesa-dri libglx-mesa0 mesa-libgallium libgbm1
for d in *.deb; do dpkg -x "$d" ~/m261/root; done
export LD_LIBRARY_PATH=$HOME/m261/root/usr/lib/aarch64-linux-gnu
export LIBGL_DRIVERS_PATH=$HOME/m261/root/usr/lib/aarch64-linux-gnu/dri
MESA_LOADER_DRIVER_OVERRIDE=zink MESA_GL_VERSION_OVERRIDE=4.3 MESA_GLSL_VERSION_OVERRIDE=430 blender
```

## Recommendation

1. Document the Zink recipe for Blender and other programs that need SSBOs (done here and in
   [compatibility.md](compatibility.md)). Don't make it a default.
2. Don't build virgl on ANGLE. Look at it again only if KosmicKrisp gets geometry shaders, and then compare it with Zink.
3. Follow KosmicKrisp upstream for `geometryShader`, `VK_EXT_custom_border_color` and `fillModeNonSolid`. Each of these
   helps DXVK ([directx-on-linux.md](directx-on-linux.md)) and Zink at once.
4. In Blender on Zink, use the patched Zink above (no abort, but a wrong outline) or turn off "Outline Selected" before
   using Solid X-ray. Geometry shaders (emulated, or from KosmicKrisp) would give the right outline.
