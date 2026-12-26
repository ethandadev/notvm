# Our own Vulkan on Metal: the plan

Design and experiments, 25 December 2026. Gate G0 is decided, and V0 is reached: "What V0 measured".
The second milestone is together on the branch `vulkan-joined`: vkcube runs in a guest, and the speed that G2 asks for
is missed: "What the second milestone measured".
What runs today is in [vulkan-plan.md](vulkan-plan.md), [directx-on-linux.md](directx-on-linux.md) and [gl-on-angle.md](gl-on-angle.md).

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

**G0 is decided (26 December 2026): we go on.** Patched KosmicKrisp needs 1.014 ms for the 2,000-draw frame (median of 11
runs, on a busy Mac), unpatched 1.086 ms; 0.65 ms was asked. The GPU's part of it is about 0.53 ms, patched or not.

The design cut V0 into tasks 0 to 8. They are done here by **five engineers at once**, who cannot talk to each other.
Task 0, the contract, is in the tree: the crates, the types where the parts meet, and behind each part something that
builds. Every file has one owner. A part that is not there yet is a simple version that works (memory, queue), a stub
that says yes and does nothing (pipelines, descriptors, recording, encoding), or one that refuses (Metal, the
translator).

### The seams

| Between | Where | What it fixes |
|---|---|---|
| the core and the GPU | `notvm-mtl/src/api.rs`: the traits `Gpu` and `Frame` | every call to Metal, and who checks what. `fake.rs` is a GPU that writes down what it was asked |
| the translator and the core | `notvm-msl/src/layout.rs`, and `Options` and `Msl` in `translate.rs` | the bytes of a draw's root and of a descriptor set, Metal's buffer indices, the names of values between stages. `reference/` has the bench's shaders written by hand to this |
| memory and its users | `notvm-vk/src/memory/`: `Memory::alloc`, `Slice`, `Uploads::writer`, `Writer::push` | a slice gives itself back when it is dropped |
| encoding and the queue | `notvm-vk/src/encode.rs`: `Encoded`; `queue.rs`: `frame`, `submit`, `retire` | the queue keeps an `Encoded` until the GPU is done, then reuses its frame |
| the front end and the core | `notvm-vk/src/device.rs` and `types.rs` | one function for each thing Vulkan asks. `caps.rs` has the limits a front end reports |

Rules of the seams: **signatures and layouts that are public now stay as they are.** What is private, and what is
behind them, belongs to the file's owner. Who finds a seam wrong works around it and says so in the report; only the
owner may *add* to a shared file, and only what breaks nobody. Nobody adds a dependency, or edits the root `Cargo.toml`,
this plan or `fuzz/`.

Decided on the way: a shader finds everything through one address, the root, at buffer index 0; Metal fetches the vertex
attributes; the translator turns `y` over. Ranges are checked when a command is recorded. A list is encoded when its
recording ends, and again when it is submitted again. The interface and the bench take Vulkan's C types from the crate
`ash`, without its loader; nothing else does. Left for V1, and refused until then: blending, depth, more than one level,
layer or sample, textures in descriptors, views of another format, exported memory.

### The tasks

| Task | Of the design | Owns |
|---|---|---|
| **metal** | 1, 2, 6 | `crates/notvm-mtl/` but for `api.rs`; in `crates/notvm-vk/src/`: `memory/`, `queue.rs`, `sync.rs` |
| **core** | 4, 5 | the rest of `crates/notvm-vk/`, its tests included; `crates/notvm-mtl/src/api.rs` |
| **shaders** | 3 | `crates/notvm-msl/` |
| **icd** | 7, 8 | `crates/notvm-vk-icd/`, `tools/vkbench/` |
| **venus** (beside it) | step D | `crates/notvm-venus/`, `tools/venus-gen/`, `NOTICE.md` |

- **metal.** Metal 4 behind `Gpu`, with every `unsafe` in `metal/`; memory in 64 MB heaps cut into slices, uploads in
  kept blocks, a queue that lets submits overlap. *Done when* its example draws the triangle within 5% of raw Metal 4
  (0.16 ms) and records 10,000 heavy draws in 1.0 ms; 1,000 allocations of 64 KB and the next frame take under 3 ms; a
  million random allocations never overlap; submitting nothing and waiting takes 0.11 ms or less.
- **core.** Pipelines, descriptor sets, recording and encoding, on the fake GPU and with the shaders of `reference/`.
  *Done when* the fake's log of the bench's frame is right call by call and byte by byte, nothing outside a buffer can
  be named, two threads that make one pipeline get one, and recording and encoding take 150 ns or less a heavy draw.
- **shaders.** The translator for the bench's shaders first, then vkmark's 55 opcodes. *Done when* the bench's draw what
  the reference draws, vkmark's 17 compile in Metal, 12 small compute shaders give the right numbers, and ten minutes of
  spoiled SPIR-V cause no panic.
- **icd.** The bench first, measured on KosmicKrisp; then the interface: the loader's handshake, handles, the
  commands the bench calls, property queries that report only what works. *Done when* the loader lists the driver, the
  bench runs through it on the fake GPU, and two runs of the bench on KosmicKrisp agree within 5% on a quiet Mac.
- **venus.** The generator of the decoder from the published XML, then instance, device and the other objects, memory
  and submission. *Done when* the stream of the bench's whole program is decoded, virglrenderer's decoder reads the same
  stream the same way, and spoiled streams end in an error.

**Putting it together** comes after the five: merge in the order shaders, metal, core, icd; no two touch one file. V0 is
finished when the bench's first five rows run on our driver with every picture equal to KosmicKrisp's, and Metal's
validation is silent. The validation layers of Vulkan are not on this Mac, so that check of the design waits.

### What V0 measured

**V0 is reached (27 December 2026), but the heavy draws are not faster yet.** The five parts are together. Through the
Vulkan loader the bench draws all its rows on our driver; every picture has the same bytes as KosmicKrisp's. Metal's API
and shader validation, with its warnings printed, say nothing. No guest was started, and Vulkan's validation layers were
not run. Our decoder of the Venus stream is tested on its own; it is not connected to the driver.

Median of 7 runs in turn against KosmicKrisp 26.3.2 with patches 0001 to 0008, M3 Max, load average 13 to 20, whole
frame (recording and submitting, then the wait) in ms:

| Row | patched KosmicKrisp | ours | recording, patched / ours |
|---|---|---|---|
| empty | 0.059 | 0.066 | 0.001 / 0.001 |
| triangle | 0.194 | 0.176 | 0.010 / 0.008 |
| 2,000 heavy draws | **0.660** | **0.732** | 0.334 / 0.431 |
| 10,000 heavy draws | **2.452** | **3.264** | 1.607 / 2.083 |
| 10,000 draws that change nothing | 1.902 | 0.951 | 0.937 / 0.415 |
| 100 passes | 6.196 | 4.064 | 0.592 / 0.328 |

The 2,000 draws as the only row, 11 runs in turn: patched 0.961, Homebrew's 26.3.1 1.052, ours 0.999 ms.

- **G2 would stop us today.** It asks for 25% less than the patched driver at 2,000 draws; ours takes 4% more alone and
  11% more after the other rows. With 10,000 it takes a third more.
- **Where it goes.** In a profile of the 10,000 heavy draws, two thirds of the recording is encoding: about a third of
  the recording is inside Metal's own draw call, a fifth is setting the draw's state, root and addresses. The last third
  is checking and storing the commands. The core alone takes 113 ns a heavy draw on the fake GPU (150 asked), the whole
  driver about 208 ns.
- **First to try, none of it tried:** a table of addresses for each stage, as Metal looks at the fragment shader's
  arguments again whenever a vertex buffer changes; writing the root straight into the upload block, without building
  and comparing a copy; one block of roots with an offset in the draw.
- The metal task's own targets, on the trait and without the C interface: the triangle 0.168 ms (within 5% of 0.16
  asked), recording 10,000 heavy draws 0.76 ms (1.0 asked), submitting nothing and waiting 0.062 ms (0.11 asked). A
  thousand allocations of 64 KB and the next frame take 2.1 ms in new memory (3 asked), but 5.4 ms in memory used before,
  which has to be cleared.

## The second milestone, in tasks

V1 (vkcube in a Linux guest), the speed that G2 asks for, and the first joint of step D, cut for **four engineers at
once** (27 December 2026). All of it starts from and ends on branches; `vulkan-step` holds the seams below, on V0 and
the main of that day.

### The seams

| Between | Where | What it fixes |
|---|---|---|
| draws and everything else | `record.rs`, `encode.rs`, `device/commands.rs` and `metal/frame.rs` have the draws; `record/passes.rs`, `encode/passes.rs`, `device/commands/submit.rs` and `metal/frame/pass.rs` the passes, copies and submits | two people work on one path without one file |
| the core and the GPU | `notvm-mtl/src/api.rs` | levels, layers, linear textures, views, samplers, depth, blending, copies between textures; `set_address` names its stages; `write_with` writes in place. `fake.rs` has all of it, `metal/` refuses it |
| the front ends and the core | `notvm-vk/src/types.rs`, `Device::{create_view, create_sampler, linear_rows}` | the same things in Vulkan's sense. The core refuses them until **pictures** is in |
| the interface's draws | `notvm-vk-icd/src/draw.rs` | apart from the rest of the commands |
| the decoder and the core | the new crate `notvm-venus-driver`: `CoreDriver` | it is a `Driver` of the decoder, and refuses everything |

The rules of the first milestone's seams hold: public signatures stay, only a file's owner adds to it, nobody adds a
dependency.

### The tasks

| Task | Owns |
|---|---|
| **speed** | in `crates/notvm-vk/`: `src/record.rs`, `src/encode.rs`, `src/device/commands.rs`, `src/memory/`, `examples/`, `tests/log.rs`, `tests/bench.rs`; `crates/notvm-mtl/src/metal/frame.rs`; `crates/notvm-vk-icd/src/draw.rs` |
| **pictures** | the rest of `crates/notvm-mtl/`; in `crates/notvm-vk/src/`: `record/`, `encode/`, `device.rs`, `types.rs`, `objects.rs`, `descriptor.rs`, `pipeline.rs`, `format.rs`, `caps.rs`; the other files of `crates/notvm-vk/tests/`; `crates/notvm-msl/` |
| **guest** | `crates/notvm-vk-icd/` but for `src/draw.rs`; `tools/vkbench/` |
| **decoder** | `crates/notvm-venus-driver/`, `crates/notvm-venus/`, `tools/venus-gen/`; in `crates/notvm-vk/src/`: `device/commands/submit.rs`, `queue.rs`, `sync.rs` |

- **speed.** First a table of addresses for each stage, then roots written in place, then one block of roots with an
  offset. *Done when* the 2,000 heavy draws take 25% less than patched KosmicKrisp in runs in turn, or a profile shows
  what is left and why it cannot go; the 10,000 are no slower than the patched driver's in any case.
- **pictures.** Textures with levels and layers, views, samplers, depth, blending, linear images, copies between them,
  in the core and in Metal. *Done when* a textured, blended cube with depth has the right pixels on the GPU, Metal's
  validation is silent, and no random command names memory outside what it was given.
- **guest.** Render passes, samplers and the rest of what vkcube calls, in the interface; our driver loaded by
  virglrenderer's render server. *Done when* a guest's `vulkaninfo` names our driver and draws with it, and, with
  pictures merged, vkcube is right for ten minutes.
- **decoder.** `CoreDriver` on the core. *Done when* the bench's stream, with its real shaders, draws the picture whose
  hash the bench has through the Vulkan loader, and the cost of a heavy draw from bytes to Metal is measured. Also two
  faults of V0 in the core: a wait for a semaphore does not order the GPU's work (`Queue::order` is never called), and a
  timeline's value is seen before the GPU is done.

**Putting it together:** speed, pictures, decoder, guest; then vkcube, and the bench again.

**G2 is close to the floor.** With the last numbers (patched 0.660 ms after the other rows) it asks for 0.495 ms at 2,000
draws; raw Metal 4 took 0.48 to 0.49 ms, on another day and with less other work. Ours spends about 0.30 ms of its 0.73
after recording, so recording would have to fall from 0.43 to about 0.19 ms, some 97 ns a draw, where raw Metal needs
about 90. If speed ends near that and still misses the gate, whether to go on is the owner's decision, not the
engineer's.

### What the second milestone measured

**The four parts are together (27 December 2026, branch `vulkan-joined`). vkcube is right in a Linux guest. The speed
asked of the heavy draws is missed, both at 2,000 and at 10,000.** What follows was measured on the joined branch, on an
M3 Max with other work running beside it, unless it says otherwise.

Median of 7 runs in turn, load average 8 to 15, in ms. *Before* is `vulkan-step`, the driver these tasks began with:

| Row | patched KosmicKrisp | before | ours | recording, patched / before / ours |
|---|---|---|---|---|
| empty | 0.082 | 0.077 | 0.082 | 0.001 / 0.001 / 0.001 |
| triangle | 0.188 | 0.166 | 0.167 | 0.010 / 0.008 / 0.007 |
| 2,000 heavy draws | **0.697** | 0.747 | **0.685** | 0.335 / 0.432 / 0.384 |
| 10,000 heavy draws | **2.500** | 3.352 | **3.055** | 1.617 / 2.127 / 1.841 |
| 10,000 draws that change nothing | 1.938 | 0.947 | 0.902 | 0.929 / 0.421 / 0.397 |
| 100 passes | 6.360 | 3.919 | 3.940 | 0.649 / 0.340 / 0.320 |

The 2,000 draws as the only row, 11 runs in turn, load 7 to 10: patched 0.972, before 0.966, ours 0.921 ms. Every
picture has the same bytes as patched KosmicKrisp's, also in two rows that are not in the default list: 2,000 draws in
a render pass (0.909 patched, 0.942 ours) and a textured cube with depth (0.179 and 0.179; 5 runs, load 11 to 13).

- **G2 is missed.** It asks for 25% less than the patched driver at 2,000 draws; ours takes 2% less after the other
  rows and 5% less alone, which is within the spread of the runs. By the gate's own words this is a stop. Whether to go
  on is the owner's decision.
- **The 10,000 heavy draws are 22% slower than the patched driver's**, where no slower was asked. They are 9% faster
  than before.
- **What helped:** roots written straight into the upload block, fewer checks a draw, and lists that keep their room.
  A heavy draw costs the core 85 ns on the fake GPU (107 before), and 277 to 294 ns on Metal in the same example.
- **What did not help**, measured by the speed task on its own branch: a table of addresses for each stage was about
  9 ns a draw slower. One block of roots with an offset would win 6 ns at most, and needs the translator changed.
- **What is left**, from that task's profile: Metal's own encoding of the draw's state, then three read locks on the
  objects and one on the sets in every draw. About 0.32 ms of the difference at 10,000 is after recording and is not
  explained. One lead was not followed: not giving the root to fragment shaders that ignore it saved 7 ns in a trial.

**In a guest** (Debian 13, Mesa's Venus 26.1.6, virglrenderer's render server with our driver): `vulkaninfo` names
"Virtio-GPU Venus (notvm (Apple M3 Max))", and `tools/vkbench/guest-check.py` reads back what it copied. vkcube is right
in screenshots at the start and at the end of nearly 11 minutes under X11, with `MTL_DEBUG_LAYER=1` and no message from
it; the render server's footprint stayed at 461 MB. Shader validation was not on there, and the machine ran without
notvm's own sandbox, in which Vulkan has not been tried.

**The decoder on the core:** the bench's stream with its real shaders draws the three pictures of the bench through the
loader (triangle, 2,000 and 10,000 heavy draws). A heavy draw costs 377 ns from the guest's bytes to Metal, 329 ns into
the fake GPU. That is recording alone, without the submit; the profile of the decoder task points at looking up the
guest's handles and at an allocation for each command. 5,099 spoilt streams on Metal, 30 seconds of them, ended in an
error or a picture, never in a panic or an abort; the task ran some 850,000 on the fake GPU before the join. Both faults
of V0 are mended: a wait for a semaphore orders the GPU's work, and a timeline shows a value only when the GPU is there.

Metal's API and shader validation said nothing in one round of all eight rows, in the picture tests and in the
decoder's.

**Mended while joining:** the decoder's driver did not say that an image may have views of other formats, reported no
layers, samplers, depth or blending although the core has them, and cleared a whole image when one level of it was
named. The interface lost the sets of a pool that could not be reset, refused `vkCmdClearColorImage`, and gave the room
of a command buffer away at each reset.

**Not there yet:**

- *Images:* whole-number formats, storage images, depth that is sampled or linear, linear images with levels or
  layers, more than one sample, attachments of several levels or layers, clearing a part of an image, clearing depth
  outside a pass.
- *Commands:* compute, queries, blits, resolves, events, indirect draws, `vkCmdUpdateBuffer`, copies between descriptor
  sets, update templates. `vkCmdFillBuffer` takes at most 64 different words in a device's life.
- *Waiting:* a submit that waits for a timeline value nobody has promised holds back every later submit of its queue.
  When such a held submit fails later, a wait for its fence can hang.
- *Our own render server:* `CoreDriver` has no shared, imported or exported memory, answers no question about image
  formats, and nothing starts it in place of virglrenderer.
- *Not run:* Vulkan's validation layers, vkmark, the conformance suite, other Apple GPUs.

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
