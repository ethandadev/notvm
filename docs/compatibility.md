# Apps and games in a Linux guest

Tried on 2026-12-18 with notvm 0.8.0 (this checkout, `./build.sh`, `NOTVM_BIN=target/release/notvm`) and
virglrenderer 1.3.0 built by `scripts/build-virgl.sh` with the patches in `patches/virglrenderer` (0012 is new, see
below). Guest: the Debian 13 lab machine ([lab-vm.md](lab-vm.md)), arm64, kernel 6.12.121, Mesa 25.0.7 for OpenGL and
26.1.6 (backports) for Vulkan. Host: M3 Max, macOS 26. The guest ran headless, with no window on the Mac.

Most runs used 2 vCPUs and 4 GiB (`--cpus 2 --mem 4096`). The first few used 4 vCPUs while `apt` was installing in the
background. Every run was short, and no benchmark was repeated, so a figure here is a rough single timing, not a
benchmark. [benchmarks.md](benchmarks.md) has the careful numbers.

## Results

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
| Blender | 4.3.2 | `--vulkan` | issue | `blender -b` (no display) loads the default scene and runs Python: 1.4 s. Its window cannot start: it needs OpenGL 4.3, and the guest has 4.1 (macOS's OpenGL stops at 4.1); `--gpu-backend vulkan` refuses Venus because KosmicKrisp has no geometry shaders. Cycles and EEVEE renders were not run (see below) |
| glmark2 | 2023.01 | `--vulkan` | works | build, texture, phong and refract scenes off screen, 3 s each: score 1395 (1431 before patch 0012) |
| vkcube | 1.4.304 | `--vulkan` | works | 600 frames on Venus ("Virtio-GPU Venus (Apple M3 Max)") |
| vkmark | 2025.01 | `--vulkan` | works | the whole suite at 1280x720 scored 346, run while `apt` was busy in the guest; benchmarks.md has 947 on an idle machine |
| SuperTuxKart | 1.4 | `--vulkan` | works | the lighthouse profile run: 118 FPS (30 s, 4 vCPUs) and 114 FPS (10 s, 2 vCPUs); it renders through OpenGL ES 3.0 |
| 0 A.D. | 0.27.0 | `--vulkan` | works | the recorded replay with its Vulkan renderer (`scripts/bench/game-bench.sh vulkan 0ad-vk 1`, 4 vCPUs): 57.5 FPS |
| OpenArena | 0.8.8 | `--vulkan` | works (started only) | starts in a window on an OpenGL 4.1 core context and draws its intro; not played |
| Luanti | 5.10 | | not tried | installed, not run |
| Sound | | | not tried | the lab machine runs with `--no-audio`; a run with the sound card would play through the Mac's speakers |

### What was fixed

- **OpenGL 3 and 4 in the guest** (`patches/virglrenderer/0012`). The guest used to get OpenGL 2.1 (compatibility) and
  no core profile at all, although virglrenderer had OpenGL 4.1 under it. The cause was multisampling: macOS has
  `GL_ARB_texture_storage` but not `GL_ARB_texture_storage_multisample`, and virglrenderer only tried
  `glTexStorage2DMultisample` for every format that takes `glTexStorage`, so it tried none of them, the guest saw
  `GL_MAX_SAMPLES = 1`, and Mesa, which needs 4 samples for OpenGL 3.0, stopped at 2.1. With the patch, `glxinfo -B`
  says `4.1 (Core Profile)` and `4.1 (Compatibility Profile)`, and `GL_MAX_SAMPLES` is 4. This matters for any program
  that asks for OpenGL 3.3 core (Godot, many newer games, Wine's `wined3d`). The app's bundled library has the patch
  once it is rebuilt with `scripts/build-virgl.sh`; Homebrew's does not.

### Not notvm's

- **No NTP.** `systemd-timesyncd` in the guest never synchronised, but the Mac could not reach NTP servers on port 123
  either (this network blocks it). The guest's clock was 0.14 s behind the Mac's after 15 minutes, which is within the
  one second the RTC gives at boot.
- **Downloads** ran at about 0.5 MB/s in the guest, the same as on the Mac at that moment.

### Not tried

Blender Cycles and EEVEE renders, long game runs and repeated benchmarks (kept out to keep the Mac cool and quiet),
Luanti, Xonotic (not in Debian 13), sound (`aplay`, `pw-play`), Docker itself (Podman was used), and Firefox or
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
