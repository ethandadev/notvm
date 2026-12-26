# What works: systems, apps and games

## Systems

Tried in December 2026 on an M3 Max with notvm 0.8.0 to the code of 1.0.0. Only ARM (arm64) systems run.

| System | Result | How far it was tried |
|---|---|---|
| Debian 13 | **works** | installed with its network installer; the system most of the testing is done on: apps, games, 3D, snapshots, suspend |
| Arch Linux ARM | **works** | used with a KDE Plasma desktop and 3D, from a disk made by this project's scripts; the Archboot installer the app offers was not tried through to the end |
| OpenBSD 8.0 | **works** | installed with its installer, network and disk; text only, no desktop tried |
| Windows 11 ARM | **works, with limits** | on a machine made by 0.9.0: installed with TPM and Secure Boot, runs to the desktop. No 3D, and little else tried. On a machine made by 1.0.0: the installer starts and sees its disk, nothing further tried |
| Ubuntu 26.04 | **boots** | the official cloud image: network, disk, restart and power button. Not its installer or a desktop |
| Fedora 45 | **boots** | the official cloud image, the same checks. Not its installer or a desktop |
| FreeBSD 15.2 | **boots** | the official VM image, the same checks; its installer starts. Not installed, no desktop |
| NixOS 26.11 | **boots** | its installer, to a shell with network and disk. Not installed |
| Alpine Linux | **boots** | its kernel, to a shell. Not installed |
| macOS | **not proven** | the app can fetch it and start its installation on Apple's Virtualization framework, but no installation has been finished in a test |
| Windows or Linux for Intel PCs | **doesn't run** | single x86-64 programs can run inside an ARM Linux: [x86 programs](x86-programs.md) |

A system that isn't listed was not tried. An ARM Linux that starts from UEFI, as most do, has a good chance. The exact
checks are in [Systems tried](command-line.md#systems-tried).

## Apps and games in a Linux guest

**Versions.** The first apps (18 December 2026) were run with notvm 0.8.0 and with the 0.9.0 checkout, before the release.
The games, Godot, Wine and Blender (19 December) and the Zink runs (20 December) were run with builds of the checkout
after 0.9.0 was released; it still reported 0.9.0, as the version number had not been changed, so those are the code
that became 1.0.0, not 0.9.0 as released. Nothing here has been rerun on a 1.0.0 build, and the tables below keep the
results as they were found.

The Mac's side was virglrenderer 1.3.0 built by `scripts/build-virgl.sh` with the patches in `patches/virglrenderer`.
Guest: the Debian 13 lab machine ([lab-vm.md](lab-vm.md)), arm64, kernel 6.12.121, Mesa 25.0.7 for OpenGL and
26.1.6 (backports) for Vulkan. Host: M3 Max, macOS 26. The guest ran headless, with no window on the Mac.

Most runs used 2 vCPUs and 4 GiB (`--cpus 2 --mem 4096`). The first few used 4 vCPUs while `apt` was installing in the
background. Every run was short, and no benchmark was repeated, so a figure here is a rough single timing, not a
benchmark. [benchmarks.md](benchmarks.md) has the careful numbers.

### Results

"Mode" is the lab script's option (`scripts/lab-vm.sh start --vulkan` gives the 2D adapter, virgl OpenGL and Venus
Vulkan). **Works**: did what was asked. **Issue**: worked, with the problem described. **Broken**: did not work.

| App | Version | Mode | Result | What was done, timing |
|---|---|---|---|---|
| LibreOffice | 26.8 (nogui) | any | works | `soffice --headless --convert-to pdf` of a text file: 0.4 s. CSV to xlsx: 0.15 s |
| GIMP | 3.0.4 | any | works | Script-Fu batch: load a 640x480 PNG, invert, scale to 1280x960, save: 1.4 s. (GIMP 2 scripts need GIMP 3's calls: `gimp-image-get-selected-drawables`, `--batch-interpreter=plug-in-script-fu-eval`, and `--quit`, or GIMP waits for ever) |
| Inkscape | 1.4 | any | works | SVG to a 1600x1200 PNG: 0.3 s |
| ImageMagick | 7.1 | any | works | 1920x1080 `plasma:fractal`: 0.85 s |
| ffmpeg | 7.1 | any | works | 5 s of 1280x720 `testsrc2` plus a sine, to H.264 (`veryfast`) and AAC: 0.7 s |
| mpv | 0.40 | `--vulkan` | issue (guest) | Plays the H.264 file to the end with `--vo=gpu` (OpenGL, virgl) and `--vo=gpu --gpu-api=vulkan` (Venus), then segfaults on exit. It does the same with `LIBGL_ALWAYS_SOFTWARE=1` (llvmpipe), so not notvm's; `--vo=x11` exits cleanly |
| VLC | 3.0 | `--vulkan` | works | `cvlc --play-and-exit`: plays the 5 s file in 5.3 s. It logs that VA-API and VDPAU are absent (no video decoding on the GPU in the guest) |
| Python, NumPy | 3.13, 2.2 | any | works | 1000x1000 matrix product: 0.3 s (6.7 GFLOPS). Debian picked its reference BLAS (`--no-install-recommends`); install `libopenblas0` for real speed |
| gcc, make | 14.2 | any | works | `git clone` and `make -j2` of Lua 5.5: 2.5 s |
| Rust, Cargo | 1.85 | any | works | a new crate depending on `rand` 0.8, fetched from crates.io and built (debug): 19.5 s |
| Podman | 5.4.2 | any | works | `podman run --rm docker.io/library/hello-world`, pulled from Docker Hub: 20.5 s, prints "Hello from Docker!" |
| x86_64 programs (box64) | 0.3.4 | any | issue | `notvm guest x86-setup --yes`: 19 s. Debian's amd64 `hello` and ripgrep run (80 ms for a search of /usr/share/doc); amd64 xz runs at about half native speed with `BOX64_EMULATED_LIBS=liblzma.so.5`, aborts without; amd64 jq does not start (box64's libm lacks symbols). See [x86-programs.md](x86-programs.md) |
| Firefox ESR | 153.9 | any / `--vulkan` | works | `--headless --screenshot` of https://www.debian.org/: 7.9 s, a correct page. On the guest's display (`--kiosk`), a WebGL 2 page draws |
| Chromium | 156 | any | works | `--headless --screenshot` of the same page at 1280x800: 12.9 s. Logs D-Bus errors (no session bus over ssh), harmless |
| Blender | 4.3.2 | `--vulkan` | issue | Opens and works with the guest's software OpenGL: `LIBGL_ALWAYS_SOFTWARE=1 blender` (llvmpipe, OpenGL 4.5, slow viewport). On the GPU it cannot: Blender 4 needs OpenGL 4.3 with storage buffers, and macOS's OpenGL 4.1 has none (`MESA_GL_VERSION_OVERRIDE=4.3` gets past the version check, then Blender quits: "0 SSBO binding locations"); its Vulkan backend refuses Venus, which has no geometry shaders. `blender -b` (no display) runs: 1.4 s. **On the GPU via Zink:** with Mesa 26.1's Zink over Venus and `MESA_GL_VERSION_OVERRIDE=4.3`, Blender opens on the Mac's GPU and EEVEE renders the default scene in about 12 s (30.5 s on llvmpipe); the viewport works in Solid, Material Preview and Wireframe (also with X-ray). Solid with X-ray aborts on the selected object's outline (an adjacency draw without the geometryShader feature, which Metal cannot do); with Overlays > "Outline Selected" off it works, and with the opt-in patched Zink (`scripts/build-zink-guest.sh`) it no longer aborts but draws every edge as the outline. With the opt-in patched KosmicKrisp on the Mac (geometry shaders emulated with compute, `scripts/build-kosmickrisp.sh`, then `VK_DRIVER_FILES=<its folder>`) the guest's `vulkaninfo` shows `geometryShader = true` and Solid + X-ray + Outline Selected draws only the silhouette. See [gl-on-angle.md](gl-on-angle.md) |
| glmark2 | 2023.01 | `--vulkan` | works | build, texture, phong and refract scenes off screen, 3 s each: score 1395 (1431 before patch 0012) |
| vkcube | 1.4.304 | `--vulkan` | works | 600 frames on Venus ("Virtio-GPU Venus (Apple M3 Max)"); about 280 FPS (MangoHud's log, 14 s) |
| vkmark | 2025.01 | `--vulkan` | works | the whole suite at 1280x720 scored 346, run while `apt` was busy in the guest; benchmarks.md has 947 on an idle machine, and 1465 with 1.0.0's faster path |
| SuperTuxKart | 1.4 | `--vulkan` | works | the lighthouse profile run: 118 FPS (30 s, 4 vCPUs) and 114 FPS (10 s, 2 vCPUs); it renders through OpenGL ES 3.0 |
| 0 A.D. | 0.27.0 | `--vulkan` | works | the recorded replay with its Vulkan renderer (`scripts/bench/game-bench.sh vulkan 0ad-vk 1`, 4 vCPUs): 57.5 FPS |
| OpenArena | 0.8.8 | `--vulkan` | works (started only) | starts in a window on an OpenGL 4.1 core context and draws its intro; not played |
| Luanti | 5.10 | `--vulkan` | works (started only) | main menu on OpenGL 4.1 (virgl); 17 FPS without focus, which is Luanti's own `fps_max_unfocused` cap |
| Godot | 4.8 | `--vulkan` | works | the whole workflow, see below: Forward+ 80 FPS and Mobile 104 FPS on Venus, Compatibility 76 FPS on virgl |
| Warzone 2100 | 4.5.5 | `--vulkan` | works (started only) | `/usr/games/warzone2100.real --gfxbackend=vulkan`: its 3D menu on "Vulkan 1.4.334 (Virtio-GPU Venus)", about 180 FPS. Debian's `warzone2100` wrapper runs it in bwrap, where it falls back to OpenGL, and fails outright when `XAUTHORITY` is unset (not notvm's) |
| SuperTux | 0.6.3 | `--vulkan` | works (started only) | menu on virgl. Was black until notvm allowed more than 4096 GPU resources at once (see below) |
| Neverball | 1.6 | `--vulkan` | works (started only) | menu on OpenGL 4.1 (virgl) |
| Extreme Tux Racer | 0.8.4 | `--vulkan` | works (started only) | player selection screen on virgl |
| X-Moto | 0.6.3 | `--vulkan` | works (started only) | profile screen on virgl |
| Hedgewars | 1.0.2 | `--vulkan` | works (started only) | its menu (Qt) |
| OpenTTD | 14.1 | `--vulkan` | works (started only) | starts and offers to download its free graphics set (not installed with `--no-install-recommends`) |
| Windows programs (Wine) | 10.0 | `--vulkan` | issue | see "Windows programs and DirectX" below |
| Sound | | | not tried | the lab machine runs with `--no-audio`; a run with the sound card would play through the Mac's speakers |

### Games on Zink instead of virgl (opt-in, 20 December 2026)

Same lab machine, with `~/zink.sh` from [gl-on-angle.md](gl-on-angle.md) (Mesa 26.1.6 Zink over Venus,
`MESA_GL_VERSION_OVERRIDE=4.3`). One short run each, 2 vCPUs; virgl numbers from the same boot.

| App | virgl | Zink on Venus |
|---|---|---|
| glmark2 (build, texture, shading, bump, off screen, 2 s each) | score 862 | score 177 |
| SuperTuxKart 1.4 (lighthouse, `--profile-time=10`) | 114 FPS (OpenGL ES 3.0) | 62 FPS; it sees only OpenGL ES 2.0 ("OpenGL version is too old", its legacy renderer); `MESA_GLES_VERSION_OVERRIDE=3.2` gives 57 FPS |
| Luanti 5.10 | OpenGL 4.1 | starts, "Using renderer: OpenGL 4.3" |
| 0 A.D. 0.27 | works | the renderer starts (`InitRenderer`); not played |
| Xonotic | not in Debian 13 | not installable from the repos |

So Zink is the way for programs that need OpenGL 4.3, but for everything that runs on virgl, virgl is 2 to 5 times faster.

### What was fixed

- **OpenGL 3 and 4 in the guest** (`patches/virglrenderer/0012`). The guest used to get OpenGL 2.1 (compatibility) and
  no core profile at all, although virglrenderer had OpenGL 4.1 under it. The cause was multisampling: macOS has
  `GL_ARB_texture_storage` but not `GL_ARB_texture_storage_multisample`, and virglrenderer only tried
  `glTexStorage2DMultisample` for every format that takes `glTexStorage`, so it tried none of them, the guest saw
  `GL_MAX_SAMPLES = 1`, and Mesa, which needs 4 samples for OpenGL 3.0, stopped at 2.1. With the patch, `glxinfo -B`
  says `4.1 (Core Profile)` and `4.1 (Compatibility Profile)`, and `GL_MAX_SAMPLES` is 4. This matters for any program
  that asks for OpenGL 3.3 core (Godot, many newer games, Wine's `wined3d`). The app's bundled library has the patch
  once it is rebuilt with `scripts/build-virgl.sh`; Homebrew's does not.

- **Games with thousands of textures** (`crates/notvm-devices/src/virtio_gpu/accel.rs`). notvm let a guest hold
  4096 GPU resources at once, and answered "out of memory" past that. SuperTux keeps over 5,000 small textures, so
  the rest never existed on the Mac and its window stayed black (the log showed `GPU command 0x204 failed (0x1201)`,
  then virglrenderer's "Illegal resource"). The count is now 65,536; the 2 GiB total in bytes is unchanged and is what
  bounds the Mac's memory.

- **Godot's particles froze the window** (`patches/virglrenderer/0023`, `0025`) with the Compatibility renderer: "Unknown
  1282", then "Illegal command buffer". The host ended a transform feedback while another program was in use, which
  Apple's OpenGL refuses. A copy of what such a feedback wrote could also come too early.
- **Cool Retro Term lost letters** (`0026`), and before `0022` kept old ones for ever. Qt copies its cache of letters to
  a larger picture, and the guest drew from the new one before the copy was in it.
- **One program could stop the 3D of all** (`0024`): on Vulkan, by asking for the sync file of a semaphore nobody
  signals, or after its own device was lost. Now only that program loses its device.

### Not notvm's

- **Chromium's WebGPU over Vulkan** (`--enable-unsafe-webgpu --use-vulkan=native`, `--use-angle=vulkan`) loses its GPU
  process once and goes on without the Mac's GPU. Chromium asks for a semaphore of a kind (`OPAQUE_FD`) that Mesa's
  Venus says it doesn't have, the Mac's driver refuses it, and Venus doesn't tell Chromium.
- **GZDoom started straight into a map** (`+map map01`, `-warp 1`) is black on OpenGL, with Mesa's software drawing too.
  From its menu it is drawn right.
- **No NTP.** `systemd-timesyncd` in the guest never synchronised, but the Mac could not reach NTP servers on port 123
  either (this network blocks it). The guest's clock was 0.14 s behind the Mac's after 15 minutes, which is within the
  one second the RTC gives at boot.
- **Vulkan programs crash as they exit** (Godot): a worker thread jumps into Mesa 25.0's Venus driver after the
  Vulkan loader unloaded it. lavapipe exits cleanly, and so does Venus with the driver kept loaded:
  `LD_PRELOAD=/usr/lib/aarch64-linux-gnu/libvulkan_virtio.so`.
- **Downloads** ran at about 0.5 MB/s in the guest, the same as on the Mac at that moment.

## Godot

Godot 4.8's official arm64 build (`Godot_v4.8-stable_linux.arm64.zip` and the export templates, both checked against
Godot's SHA512-SUMS), with a small project made for the test: a lit, shadowed cube under a procedural sky, timed over
600 frames. Every step of a normal workflow worked:

- `--headless --import`
- running it with each renderer: Forward+ (Venus) 80 FPS, Mobile (Venus) 104 FPS, Compatibility (virgl, OpenGL 4.1)
  76 FPS, all drawing the same picture
- the editor (`-e`) on Venus, and Play from the editor
- `--headless --export-release "Linux"` with the official templates, and the exported game: 102 FPS on Venus

The only problem was the exit crash under "Not notvm's".

## Windows programs and DirectX

Short answer: not yet with Debian's packages ([directx-on-linux.md](directx-on-linux.md) has a patched DXVK under box64 drawing D3D9 and D3D11). Debian's Wine on arm64 runs only ARM64 Windows programs (x86 games need an emulator layer
that Debian does not package), and Direct3D 10 and 11 need what macOS's graphics lack.

- **Wine hangs at start on this Mac** until the guest boots with `arm64.nobti` on the kernel's command line. Debian's
  Wine 10 marks its `ntdll.so` as using Branch Target Identification, but `__wine_syscall_dispatcher` has no landing
  pad, so on a CPU with BTI (the M3 has it, and notvm passes it through) every call into it is an illegal instruction
  and `wineboot` spins on it. With `arm64.nobti` the prefix is made in 15 s. Not notvm's; any arm64 machine with BTI
  would do the same.
- **wined3d over OpenGL** (Wine's own Direct3D): a Direct3D 11 test program (an ARM64 build with llvm-mingw) gets a
  device, but only at feature level 9_3, because macOS's OpenGL 4.1 lacks what wined3d needs for 10_0 and later. Its
  shaders then failed in Wine itself ("Failed to parse DXBC" from shaders Wine's own compiler made).
- **wined3d over Vulkan** (`WINE_D3D_CONFIG=renderer=vulkan`) refuses Venus (`DXGI_ERROR_UNSUPPORTED`), and **DXVK**
  needs geometry shaders, which Venus does not have (KosmicKrisp, under it, has none, as Metal has none; an opt-in
  patched KosmicKrisp has them, emulated with compute, and DXVK has not been tried on it: [gl-on-angle.md](gl-on-angle.md)). Debian's
  DXVK package, built the old Winelib way, did not load into Wine 10 at all.

So older Direct3D 9-class programs built for ARM64 have a chance through wined3d; Direct3D 10/11 games do not, until
there are geometry shaders on Metal or an OpenGL past 4.1.

### Not tried

Blender Cycles, long game runs and repeated benchmarks (kept out to keep the Mac cool and quiet),
Xonotic (not in Debian 13), playing the games past their menus, x86 Windows programs (FEX or box64 with Wine), sound (`aplay`, `pw-play`), Docker itself (Podman was used), and Firefox or
Chromium with a full desktop session.

## How to reproduce

```sh
./build.sh
scripts/build-virgl.sh                       # virglrenderer with patches/virglrenderer, into build/virgl
NOTVM_BIN=target/release/notvm scripts/lab-vm.sh start --vulkan --cpus 2 --mem 4096
scripts/lab-vm.sh ssh 'sudo apt-get install -y --no-install-recommends firefox-esr chromium \
  libreoffice-writer-nogui gimp blender inkscape vlc mpv ffmpeg python3-numpy build-essential rustc cargo podman \
  luanti openarena imagemagick'
scripts/lab-vm.sh ssh 'DISPLAY=:0 glxinfo -B | grep -E "core profile version|^OpenGL version"'
scripts/lab-vm.sh ssh 'soffice --headless --convert-to pdf /etc/os-release --outdir /tmp'
scripts/lab-vm.sh ssh 'firefox-esr --headless --screenshot /tmp/ff.png https://www.debian.org/'
scripts/lab-vm.sh ssh 'podman run --rm docker.io/library/hello-world'
scripts/lab-vm.sh shot screen.png            # what the guest's display shows
scripts/lab-vm.sh stop
```

The other rows' commands are in the table. A clone of the lab disk (`cp -c ~/notvm-lab/lab.img <dir>/lab.img`, with
`NOTVM_LAB=<dir>` and its own `LAB_SSH_PORT`) keeps the pristine machine untouched.
