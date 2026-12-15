# Graphics benchmark

`scripts/bench-gpu.sh` boots a clone of a Linux disk headless, runs graphics programs inside it and prints a table of
frames a second. It opens no window. [docs/benchmarks.md](../docs/benchmarks.md) has the numbers it has produced.

```sh
cargo build --release
scripts/bench-gpu.sh --image artifacts/arch-uefi.img --test-image --rounds 3 --label "my change"
scripts/bench-gpu.sh --image artifacts/arch-uefi.img --test-image --tools --vulkan   # glmark2 and vkmark, if installed
```

## What it does

1. Refuses to run if a `notvm` is already running (the load would skew the numbers) unless `--force`. It never stops one.
2. Clones the disk with `cp -c` (an APFS clone: instant, and no data is copied) into a new directory, and starts the guest
   with `--disposable` as well, so even the clone is not written. The clone is deleted when the script ends. The disk
   you name is only ever read.
3. Boots it with `--gpu` and `NOTVM_3D=1` (and `NOTVM_VULKAN=1` with `--vulkan`), logs in on the serial console, mounts
   a shared folder holding the benchmark, and runs it `--rounds` times in the one boot.
4. Prints a markdown table with the median of the rounds, and each round's value.

Nothing is installed in the guest and nothing is downloaded. What the guest does not have is listed as "not installed".

## The programs

| Program | Needs | What it measures |
|---|---|---|
| `scripts/bench/egl_bench.py` | Python and Mesa, which the Arch image has | Four scenes drawn off screen with OpenGL ES 3 in a 1280×720 framebuffer: a clear, 5,000 triangles, a heavy fragment shader, and a 1 MiB texture upload every frame. Each is run **synced** (the guest waits for the GPU after every frame, as glmark2 and vkmark do, so it measures the round trip to the Mac's GPU) and **free** (it waits after every eight frames, so it measures throughput) |
| `glmark2`, `vkmark` | installed in the image, with `--tools` | Their own scores. vkmark needs `vulkan-virtio` and `--vulkan` |
| `vulkaninfo` | installed in the image, with `--tools` | Which GPU the guest's Vulkan names |

## Logging in

The image must be the project's own test image (`scripts/make-uefi-disk.py` makes one; its root password is the one
`scripts/guest-run.py` types, as in `tests/boot_arch.sh`). `--test-image` is you saying that it is. **A disk with a
password of your own cannot be benchmarked this way**: the script has no way to know the password and does not guess one.
For such a machine (a KDE desktop you installed yourself, for instance), log in on its window, or give it an autologin
and a startup script, and run `egl_bench.py` there by hand: it has no dependencies beyond Python and Mesa.

## Comparing two builds

Build each, then run the script once for each with `--bin`:

```sh
scripts/bench-gpu.sh --image artifacts/arch-uefi.img --test-image --bin /path/to/notvm-before --label before
scripts/bench-gpu.sh --image artifacts/arch-uefi.img --test-image --bin /path/to/notvm-after  --label after
```

Differences under about 5% between two runs are noise on this machine: run each build at least twice, alternating, and
nothing else (a build, a browser) running meanwhile. `--extra "--timings"` adds the program's own exit counters.

## Other virtual machines

`--vz` runs the same programs under Apple's Virtualization.framework (`scripts/bench/vzrun.swift`, built with `swiftc`;
needs mtools to take the kernel out of the disk). Apple gives a Linux guest a 2D virtio-gpu only, so Mesa draws with the
guest's CPU (`llvmpipe`) there; the table in [docs/benchmarks.md](../docs/benchmarks.md) has the result.
`scripts/bench/run.py` does the CPU, disk and start-up tests against it. UTM and Parallels are not part of the harness
and have not been measured.
