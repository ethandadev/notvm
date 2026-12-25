# Our own Vulkan on Metal: the plan

Design and experiments, 25 December 2026. Nothing here is built; building starts after 1.0.0. What runs today is in
[vulkan-plan.md](vulkan-plan.md), [directx-on-linux.md](directx-on-linux.md) and [gl-on-angle.md](gl-on-angle.md).

## The decision

1. **Patch KosmicKrisp first, then decide (gate G0).** It is the fair yardstick, it helps users at once, and it may take
   much of the speed a new driver could win.
2. **If G0 says go, our half begins as a Vulkan driver (an ICD) that virglrenderer loads**, written in Rust. It reaches
   a measured comparison soonest: the same test program runs on it and on KosmicKrisp, on the Mac, with no guest.
3. **It ends with our own decoder of the Venus stream**, generated from the published XML, calling the same Rust core
   without the C interface. That is the best and safest end, and it is worth doing *even if the driver is not*: it runs
   on KosmicKrisp too, and it removes some 85,000 lines of C from the path a hostile guest reaches.
4. **Shaders: our own SPIR-V to Metal translator from the start**, with SPIRV-Cross only as a second opinion in tests.
5. **Geometry shaders become mesh shaders**, with batched compute where a mesh shader cannot do it.

**The honest answer on speed.** For a program that draws little (vkcube, vkmark, a desktop) a new driver wins about
nothing: 0.02 ms of a frame of 0.6 ms. For a frame of 2,000 draws it can win at most 0.7 ms, and the decoder another 0.3
ms, together 6% of a 60 Hz frame. Part of that 0.7 ms is two faults in KosmicKrisp that can be patched. The strong
reasons for our own are geometry shaders done well, memory safety and owning the code, not the frame rate.

## What was measured

M3 Max, macOS 26.6, KosmicKrisp 26.3.1 (Homebrew), MoltenVK 1.4.2. Small programs, 1280x720, each frame waited for.
Medians; ranges are three runs. Other work was running on the Mac, a virtual machine included, so differences under 10% mean nothing.
"Raw Metal 4" is a floor: it does none of a driver's bookkeeping, so no real driver reaches it. The programs are
throwaway and are not in the repository.

| Frame | KosmicKrisp | Raw Metal 4 | MoltenVK (1 run) |
|---|---|---|---|
| nothing, submit and wait | 0.09 to 0.11 ms | 0.10 ms | 0.02 ms |
| clear and one triangle | 0.18 ms | 0.16 ms | 0.45 ms |
| 2,000 draws, state changed at each | 1.13 to 1.20 ms | 0.48 to 0.49 ms | 1.21 ms |
| 10,000 draws, state changed at each | 8.1 to 8.3 ms | 1.6 ms | 4.5 ms |
| of which recording, on the CPU | 5.2 to 5.3 ms | 0.87 to 0.89 ms | 0.9 ms (it encodes at submit) |
| 10,000 draws, nothing changed | 2.9 to 3.1 ms | 0.8 ms | 2.0 ms |
| 100 render passes, one draw each | 7.7 to 8.3 ms | 4.0 to 4.6 ms | 5.6 ms |
| first frame after 1,000 small allocations | 4.5 to 8.3 ms | - | 0.7 ms |

"State changed" is a vertex buffer, a descriptor set with an offset and 64 bytes of push constants at every draw, and a
pipeline every ten draws. One triangle on Metal 3 takes 0.38 to 0.48 ms, so **Metal 4 is the right base**.

**Why KosmicKrisp is slow with many draws** (its source, and a profile of the 10,000-draw frame):

- Any change copies its whole root table, about 2.2 KB, to new memory. A third of recording is that copy.
- It keeps only 32 upload blocks of 128 KB and makes and frees the rest every frame, each a new Metal heap. That is a
  fifth of recording at 10,000 draws. By that arithmetic it hardly occurs at 2,000.
- What remains is about 0.22 microseconds a draw, against 0.09 for raw Metal. Adding a 2.2 KB copy to every raw Metal
  draw raised the whole frame from 1.6 to 2.4-2.7 ms.

Both faults look small to fix. **The fixes were not built or measured here**; that is G0.

### Where a frame goes today

| | vkmark `vertex`, headless | A frame of 2,000 draws |
|---|---|---|
| Whole frame in the guest | 0.59 ms (1,694 FPS, [vulkan-plan.md](vulkan-plan.md)) | not measured in a guest |
| Metal's own floor | 0.16 ms | 0.49 ms |
| KosmicKrisp above the floor | 0.02 ms | 0.68 ms |
| Decoding in virglrenderer | under 0.01 ms (estimated) | 0.37 ms |
| The rest: rings, sleeps, wake-ups, the guest | about 0.4 ms (what is left over) | not measured |

The left column subtracts figures from different programs and picture sizes, so it is a guide. It says that for small
frames the time to win is in the **transport**. The ring thread sleeps in steps of 10 microseconds and doubling
(measured: 10 takes 15, 40 takes 54, 160 takes 206), and notvm polls for fences every 100 microseconds. A DirectX game
also pays for x86 translation, which may well be the largest part. No game has been measured.

## Where our half begins

**How large Venus is.** The published XML has 453 command types on the wire; 435 are ordinary Vulkan commands, reaching
244 structures. virglrenderer's generated decoder is 99,810 lines of headers (24,571 of them Vulkan's own), under
another 10,953 written by hand.

| Program | Vulkan names in its source | Of those on the wire | `vkCmd*` | Structures |
|---|---|---|---|---|
| vkmark | 80 | 67 | 21 | 52 |
| Zink (Mesa 26.3.2) | 228 | 192 | 94 | 135 |
| DXVK 3.2.1 | 323 | 241 | 114 | 182 |
| VKD3D-Proton 3.2 | 309 | 210 | 80 | 172 |
| all four together | | 287 | | 216 |

Names found by a script: an upper bound on what is called. vkcube's source was not counted.

**Can the decoder be generated?** Yes. The project's own generator is about 3,100 lines of Python (MIT) for C. virglrs
(MIT), a Rust rewrite of virglrenderer, generates its Venus decoder from the same XML with about 4,000 lines of Python.
We read them, and write our own.

**What decoding costs.** The same recorded stream of 10,000 heavy draws (4 commands and 266 bytes a draw):

| Decoder | Per draw |
|---|---|
| virglrenderer's generated C (a hash table and a lock for every handle) | 183 ns |
| a bounds-checked Rust sketch (a paged table of handles, only these five commands) | 20 ns |

A finished one will be slower: it must cope with handles made and destroyed on other threads.

| | ICD below virglrenderer | Our own decoder |
|---|---|---|
| First comparison | triangle on the Mac; then `VK_DRIVER_FILES` names it to the render server | needs vkmark's 67 commands *and* a guest or recorded streams |
| Tests | Vulkan's conformance suite, validation layers, any Mac program | recorded streams, a fuzzer, a guest |
| Hostile guest | C parses the bytes; the driver gets raw pointers and unchecked values | bad handles, sizes and ranges end in an error, in safe Rust |
| Lasting cost | the 15 virglrenderer patches stay | the Venus ones go; OpenGL still needs virglrenderer until Zink |

virglrenderer checks sizes and handles, not Vulkan's rules, so a guest can hand the driver any offset. **Every range is
therefore checked in our core, not in either front end.** GPU addresses reach everything resident in the render server's
process, so the core never makes memory resident that holds anything but this guest's data and its own command data. One
render server per machine, in its sandbox, stays.

## Shaders

| | Size | Licence | For us |
|---|---|---|---|
| SPIRV-Cross (MoltenVK uses it) | about 52,000 lines C++ | Apache-2.0 or MIT | broadest; no geometry shaders to Metal; C++ fed by the guest |
| naga (wgpu uses it) | about 20,000 lines Rust, SPIR-V in and Metal out | MIT or Apache-2.0 | built for WebGPU's subset; DXVK and Zink go past it (judged from its scope, not run) |
| Mesa's NIR and KosmicKrisp's back end | 140,000 and 28,000 shared, 5,500 its own | MIT | the best one; taking it is taking KosmicKrisp |
| **our own** | a guess: 12,000 to 15,000 lines Rust | ours | safe Rust; geometry shaders designed in |

Evidence that ours is reasonable. SPIR-V has structured control flow, so it maps to Metal's language without rebuilding
loops. vkmark's 17 shaders use 55 opcodes; DXVK's own 32 use 131, VKD3D-Proton's own 54 use 134, and all together 157. A
throwaway translator of about 140 lines turned all 17 of vkmark's into Metal source that Metal's compiler accepts (what
they draw was not checked). The shaders of *games* come from DXVK's and VKD3D-Proton's translators and were not counted;
they will need more.

The hard part is Vulkan's memory model, robustness, subgroups and Metal compiler bugs; KosmicKrisp's documented
workarounds are a list of tests to write. **Compiling will not get faster:** Metal took 36 ms for each of those small
shaders. The remedy is a cache on disk, keyed by SPIR-V and pipeline state, outside the guest's reach.

## Geometry, tessellation, transform feedback

200 draws of 500 small triangles, a geometry shader that passes triangles through (four runs):

| Way | GPU | Whole frame |
|---|---|---|
| no geometry stage | 0.70 to 0.72 ms, once 0.34 | 0.79 to 1.13 ms |
| **as a mesh shader** | 0.76 to 0.77 ms | 1.15 to 1.24 ms |
| **as compute, all of it before one render pass** | 0.96 to 1.03 ms | 1.39 to 1.52 ms |
| as compute, the pass ended at each draw | 13.7 to 14.7 ms | 16.5 to 17.8 ms |

The last is the shape of our KosmicKrisp patch (and of its tessellation): about 0.07 ms a draw. It is a model in plain
Metal, not a run of the patched driver.

- **Geometry shader:** a mesh shader that also runs the vertex shader. Fits when the output bound is inside Metal's 256
  vertices and 512 primitives a group. Not used with transform feedback or primitive queries.
- **Otherwise: batched compute.** We keep our own command list and write Metal's commands only at `vkEndCommandBuffer`,
  so a pass's compute work is moved in front of it. A barrier inside the pass is the one thing that forces a split.
- **Tessellation:** Metal 4's encoder has no patch draws (Metal 3's has). Batched compute, then an indexed draw.
- **Transform feedback:** compute writes the buffers and counters in order; the draw reads what it wrote. By the table
  that is roughly the cost of batched compute; not measured by itself. Adjacency, fans and point fill: index buffers.

## Memory

- **Zero copy already works, and ours keeps it.** A shared placement heap became a Mach memory entry, was mapped a
  second time, and showed the GPU's writes there. The render server sends such entries to notvm today.
- **Pages.** The Mac's are 16 KiB; Linux guests usually have 4 KiB. The guest is mapped at 4 KiB (`HV_IPA_GRANULE_4KB`),
  so sizes and guest addresses may be 4 KiB, but each exported allocation starts on its own 16 KiB page and is padded to
  one, or the guest would see its neighbour.
- **Metal took host memory at a 4 KiB offset**, with a 4 KiB length, and wrote only that page, also with its validation
  on. KosmicKrisp and vulkan-plan.md ask for 16 KiB, and Apple's documentation asks for page alignment, so treat this as
  undocumented. It does not gather scattered guest pages into one range: the Mac's page tables cannot. Imports are for
  buffers and linear images that are contiguous in the guest.
- **Residency.** Making 1,000 heaps and adding them to a residency set cost 7 to 11 ms; one 64 MB heap 1.8 to 2.9 ms.
  So: 64 MB heaps, cut into 16 KiB slices that can each be exported, and one residency set per device.
- **Frames.** Drawing straight into a linear image over shared memory was no slower than drawing tiled and copying (0.21
  against 0.26 ms at 1920x1200, four full-screen layers). Swapchain images are linear and shared, with no copy of ours.

## What DirectX and OpenGL need

DXVK 3.2.1 requires about 50 features and 5 extensions besides the swapchain; Venus on KosmicKrisp lacks two
([directx-on-linux.md](directx-on-linux.md)). Read from sources and Metal's headers; only what the text above says was
run.

| | Needed by | On Metal |
|---|---|---|
| block compression, dual-source blending, depth clamp and bias, multi-viewport, indirect draws, clip distance, 64-bit integers, buffer addresses, timelines, dynamic rendering | DXVK, VKD3D | native |
| wireframe (`fillModeNonSolid`) | DXVK (required), Zink | lines native; points emulated. KosmicKrisp has not turned it on |
| geometry shaders | DXVK (required), Zink's real 3.2 and up | mesh shader, or batched compute |
| transform feedback **with queries** | VKD3D (required), DXVK (optional), Zink | batched compute |
| tessellation | Direct3D 11 programs, Zink's 4.0 | batched compute |
| robust access, null descriptors | both (required) | checks written into the shader |
| 1,000,000 descriptors | VKD3D (required) | our own tables of addresses in a buffer |
| custom border colours | Zink's version check | in the shader; KosmicKrisp has it as an experiment |
| cull distance, logic operations, last-vertex colours, draw counts from a buffer, conditional rendering | mixed | emulated |
| depth bounds, sparse memory | optional | newer GPUs only (KosmicKrisp: family 10, not the M3); partly |
| `shaderFloat64`, conservative rasterization, D3D12's full tiled resources | optional, or feature level 12_1 | not at all, or far too slowly to offer |

So **Direct3D 9 to 11 is reachable; Direct3D 12 at level 12_0 is plausible; 12_1 and above is not promised.**

## The pieces

| Crate | What | `unsafe` |
|---|---|---|
| `notvm-mtl` | Metal 4 for Rust: only the calls we use, `objc2` as in the rest of the repo | here |
| `notvm-msl` | SPIR-V to Metal source: `parse`, `types`, `cfg`, `emit`, `layout`, `geometry` | none |
| `notvm-vk` | the core: device, memory, images, descriptors, command list, encoder, queues, cache. Its API is Rust types with checked ids, no Vulkan pointers | none, but for mapped memory |
| `notvm-vk-icd` | the C interface, a dylib: loader handshake, handles, chains of structures into the core's types | here |
| `notvm-venus` | generated decoder and replies, rings, contexts; a library in our own render server | rings only |
| `tools/venus-gen` | makes the decoder from `vk.xml` and Venus's two XML files (Apache-2.0 or MIT, and MIT) | - |
| `tools/vkbench` | the bench: one program, any driver, JSON out | here |

Finished size, a guess from KosmicKrisp's 31,000 lines (which lean on 230,000 shared ones in Mesa): 40,000 to 60,000.

## Milestones and gates

Numbered as in the release plan; each is compared with **patched** KosmicKrisp in the same run.

| | Works when | Measured |
|---|---|---|
| **G0** | KosmicKrisp patched: a root table split into changed parts, upload blocks kept, residency added in blocks, wireframe on | the bench above. **The gate below** |
| **V0 a triangle** | our ICD draws the bench's triangle and 10,000 draws on the Mac, pixels equal to KosmicKrisp's | the bench's first five rows |
| **V1 vkcube** | vkcube is right in a Linux guest through virglrenderer; textures, depth, render passes, the old swapchain path | screenshots; 10 minutes with Metal's validation silent |
| **V2 vkmark** | all vkmark scenes match; a chosen conformance subset passes; 0 A.D.'s Vulkan backend plays | vkmark, the 2,000 and 10,000 draws. **Gate G2** |
| **D the decoder** | our Venus decoder replaces virglrenderer's, on KosmicKrisp or ours; needs only G0's bench, so it can run beside V0 to V2 | decode cost, vkmark, a day of fuzzing with no crash |
| **V3 what Metal lacks; Zink's desktop** | geometry, tessellation, transform feedback, wireframe, border colours; Plasma on Zink at a real 4.x, no version override; Blender's outline | 200 geometry draws; glmark2 against virgl. **Gate G3** |
| **V4 a DXVK game; the default** | unpatched DXVK runs a D3D11 game for an hour; then VKD3D-Proton's samples; a week's soak | frame times against KosmicKrisp |
| **V5 a guest driver of our own** | decided by numbers | see below |

**Against the release plan's steps:** its V0 (device, memory, copies, compute, bench) should become this V0, which adds
drawing, because the numbers worth having are draws; compute moves to V3's start. Its V1, V2 and V4 match. Its V3 gains
tessellation. Two things are new: **G0**, which is the driver work already in 1.3-A and should come before V1 is
started, and **D**, a second lane that does not wait for the driver and ships if the driver is stopped.

**V5** has no case yet for Linux: with a 20 ns decoder the protocol is not the cost. Reopen it if, after D, more than
0.2 ms of a small frame is still transport that Venus itself causes. Windows needs a guest driver either way, and it
could speak Venus.

### When we stop, and improve KosmicKrisp instead

- **G0:** patched KosmicKrisp does the 2,000-draw frame in **0.65 ms or less** (stock 1.17, floor 0.49). Then speed is
  no reason. The advice is to stop the driver, do D, and rebuild the patch's geometry shaders as batched compute. Going
  on would be a choice to own the code, made knowing that.
- **G2:** ours is not at least **25% faster** than the patched one at 2,000 draws, or is slower than it by more than 3%
  in vkmark, or the conformance subset still has crashes. Stop.
- **G3:** 200 geometry draws cost more than **1.5 times** the same draws without a geometry shader. Then our main
  advantage is not there. Stop.
- **Any time:** a hostile stream that reaches memory outside the render server's own. Stop shipping until fixed.

The bench, the decoder and the shader tests serve KosmicKrisp too, so they are not lost.

## The first milestone, in tasks

G0 is one engineer's work and comes first: patches `0002` to `0004` in `patches/mesa-kosmickrisp/`, each measured alone.
V0 needs `scripts/bench` results from it, not its code. Task 0 lands alone; 1 to 7 then run side by side, each in its
own files, against the types in task 0. Every task ends with `cargo test`, `clippy` clean, and Metal's validation
silent.

- **0. The contract.** `crates/notvm-vk/src/{lib.rs,types.rs,error.rs}`, empty crates and the workspace entries. Types:
  `Id<T>` (32-bit index, 32-bit generation), `Format`, `BufferRange{buffer,offset,size}`, `ImageDesc`, `PipelineDesc`,
  `enum Cmd` (`BeginRendering`, `EndRendering`, `BindPipeline`, `BindVertex`, `BindSet`, `Push`, `Draw`, `DrawIndexed`,
  `SetViewport`, `SetScissor`, `CopyBuffer`, `CopyImageToBuffer`, `Barrier`), `enum Error`. `Range::check(size) ->
  Result<_, Error>` with overflow tests. *Done when* the other crates compile against it.
- **1. Metal bindings.** `crates/notvm-mtl/`. Device, `MTL4CommandQueue`, allocator, command buffer, render and compute
  encoders, argument table, placement heap, residency set, shared event, texture, `MTL4Compiler`. Owned types, no raw
  pointer in public. *Done when* its example draws the triangle in Rust within 5% of the Objective-C floor (0.16 ms), and
  10,000 heavy draws record in 1.0 ms or less.
- **2. Memory.** `crates/notvm-vk/src/memory/{mod.rs,heap.rs,upload.rs}`. 64 MB shared placement heaps, 16 KiB slices,
  first fit, one residency set committed at most once a submit; an upload ring of 1 MB blocks reused when the GPU is done,
  never freed while in use. `alloc(size) -> Slice{heap,offset,cpu,gpu}`. *Done when* 1,000 allocations of 64 KB and the
  next frame together take under 3 ms, a slice's Mach entry maps twice and agrees, and 1,000,000 random allocs and frees
  never overlap.
- **3. Shader translator.** `crates/notvm-msl/`. `translate(&[u32], &Layout) -> Result<Msl{source,entry,bindings},
  Error>`. The 55 opcodes and 6 GLSL functions of vkmark, plus loops and switches, Vulkan's clip space, matrices and
  packed three-part vectors in blocks. Never panics; refuses unknown opcodes by name. Limits: 4 MB in, 64 levels deep.
  *Done when* vkmark's 17 shaders and the bench's compile in Metal, 12 small compute shaders give the
  right numbers, and an hour of fuzzing finds no panic.
- **4. Pipelines and descriptors.** `crates/notvm-vk/src/{pipeline.rs,descriptor.rs,format.rs}`. A set is a run of 64-bit
  addresses and texture ids in a slice. A draw's root holds *only* the sets it uses, dynamic offsets and push constants
  the pipeline declares: at most 320 bytes for the bench. Formats: 12 common colour and depth ones. *Done when* unit tests
  check every layout byte, and two threads making the same pipeline get one.
- **5. Command list and encoder.** `crates/notvm-vk/src/{record.rs,encode.rs}`. `Recorder::push(Cmd)` into a flat arena;
  `encode(&CommandList, &mut Frame)` writes Metal 4, uploads only roots that changed, skips repeated state. Ranges are
  checked in `push`. *Done when* record and encode together take 150 ns or less a heavy draw (KosmicKrisp: 520; floor:
  88), and a list submitted twice draws twice. Until 2 and 4 land it runs on their types with stand-ins.
- **6. Queues and waiting.** `crates/notvm-vk/src/{queue.rs,sync.rs}`. Submit, fences, binary and timeline semaphores on
  one shared event a queue; one waiting thread, no polling; device loss from commit feedback. *Done when* submit and wait
  on nothing takes 0.11 ms or less, and 10,000 submits from 4 threads finish in order (tested without a GPU too).
- **7. The ICD.** `crates/notvm-vk-icd/`. The loader's handshake (interface 5 and up), handles, the commands the bench
  calls (about 60) and property queries; it reports only features that work. Unknown structures in a chain are skipped,
  never trusted. *Done when* `vulkaninfo` on the Mac lists it beside KosmicKrisp, and the validation layer is silent on
  the bench.
- **8. The bench and the pictures** (can start with G0). `tools/vkbench/`. The rows above, any driver by
  `VK_DRIVER_FILES`, drivers alternated in one run, medians and tenths as JSON, the picture saved and compared. *Done
  when* two runs of KosmicKrisp agree within 5% on a quiet Mac. V0 is finished when 8 runs on 7 with every picture equal.

## Risks

- **It is large, and correctness is most of it.** KosmicKrisp is conformant and maintained by others. The biggest risk
  is years spent to draw level. The gates are there for this; G0 comes before the work.
- **Metal's compiler** has bugs, and can crash. A failed compile must be an error to the guest, not a dead renderer.
- **Guest shaders** can hang the GPU or read stale memory of the render server. Metal's timeout ends the first; new
  memory is cleared before a guest can map or read it.

## Licences, and what was not done

Read, nothing copied: Mesa 26.3.2, venus-protocol, virglrenderer 1.3.0 and virglrs (MIT); DXVK 3.2.1 (zlib);
VKD3D-Proton 3.2 and vkmark (LGPL-2.1); SPIRV-Cross (Apache-2.0 or MIT); naga (MIT or Apache-2.0). `vk.xml` is
Apache-2.0 or MIT: a generated file keeps its notice, and `NOTICE.md` names it. **Not done:** no virtual machine was
started, so nothing here was measured in a guest; no game was run; the KosmicKrisp fixes were not built; other Apple
GPUs were not tried. The conformance suite is a test tool to install with the owner's agreement.
