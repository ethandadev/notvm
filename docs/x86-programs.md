# x86 Linux programs in an arm64 guest

notvm runs arm64 guests only. An x86_64 Linux program can still run in one through a user-space emulator, box64 or
FEX-Emu, which translates its instructions as it goes. `notvm guest x86-setup` installs one of them in a running Linux
machine over ssh and registers it with the kernel's binfmt_misc, so that an x86_64 program then starts by its name like
any other. Nothing is installed in a guest unless you run this and say yes.

Written 2026-12-18. Tried with box64 in the Debian 13 lab machine ([lab-vm.md](lab-vm.md)); FEX was not tried (see
the end). **Version: notvm 0.8.0** (a build of the checkout that day), with box64 0.3.4. The results have not been rerun
with 0.9.0 or 1.0.0 or with a newer box64, and the timings are single runs.

```sh
notvm guest x86-setup --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key            # says what it would do, then asks
notvm guest x86-setup --ssh lab@127.0.0.1:2222 -i ~/notvm-lab/key --yes      # without asking
notvm guest x86-setup disk.img --user lab --plan                             # a running machine by its disk; only say
notvm guest x86-setup --ssh lab@127.0.0.1:2222 --check                       # run the built-in x86_64 test program
notvm guest x86-setup --ssh lab@127.0.0.1:2222 --remove                      # take it off again
notvm guest x86-setup --ssh me@ubuntu.local --engine fex --rootfs            # FEX-Emu, Ubuntu guests only
```

The guest needs ssh with key login and passwordless sudo, as for `notvm scorecard`. Without a terminal to answer the
prompt (a script, CI), it changes nothing unless `--yes` is given. The work in the guest is done by
[`scripts/x86-setup.sh`](../scripts/x86-setup.sh), which is built into notvm and can also be run by hand inside a
guest (`sh x86-setup.sh plan box64`).

## What it installs

| Engine | From | In the guest |
|---|---|---|
| box64 (default) | the distribution's own archive: Debian 13 has box64 0.3.4 in main; Ubuntu's universe has one on recent releases (not checked here) | `box64` and the x86_64 C and C++ runtime as Debian's `*-amd64-cross` packages (no multiarch); about 30 MB. The package's `/usr/lib/binfmt.d/box64.conf` registers it |
| FEX-Emu | FEX's Ubuntu PPA (`ppa:fex-emu/fex`), added with its signing key pinned by fingerprint (`EDB98BFE8A2310DC9C4A376E76DBFEBEA206F5AC`) | `fex-emu-armv8.4`, `-armv8.2` or `-armv8.0`, whichever the processor's features allow (Apple's cores get 8.4) |
| FEX root file system (`--rootfs`) | FEX's own `FEXRootFSFetcher` | an x86_64 Ubuntu image in `~/.fex-emu`, about 1 GB, which FEX checks against the hash in its own list; that hash is FEX's, not pinned by notvm |

Only signed apt packages are installed. If the guest's sources have no box64 (an older Debian, another distribution),
the script stops and says so; it does not download box64 from GitHub instead. FEX is not packaged for Debian, and the
PPA's packages are built against Ubuntu's libraries, so `--engine fex` refuses a guest that is not Ubuntu.

box64 runs x86_64 programs against the guest's own arm64 libraries where it has a wrapper for them (libc, libm,
libstdc++, zlib, liblzma, SDL, OpenGL, Vulkan and many more), and runs an x86_64 copy of any other library the program
needs. Those x86_64 libraries are yours to provide: extract them from the amd64 packages (below), or point
`BOX64_LD_LIBRARY_PATH` at them. FEX instead runs the whole program, libraries and all, as x86_64 code from its root
file system, which is why it needs one.

## Tried on 2026-12-18

Debian 13 lab machine, kernel 6.12.121, 4 KiB pages, 2 vCPUs and 4 GiB, headless; host an M3 Max on macOS 26; notvm
0.8.0 from this checkout. Single runs, not benchmarks.

| What | Result | Timing |
|---|---|---|
| `notvm guest x86-setup … --yes` (box64 0.3.4, apt over the network) | works | 19 s the first time, 11 s after a `--remove` (packages cached) |
| the built-in test program (171 bytes, static, the `write` and `exit` system calls) | works | prints `hello from x86_64` |
| GNU `hello` 2.10 from Debian's amd64 package (dynamic, libc only) | works | 6 ms |
| ripgrep 14.1.1 amd64, with `libpcre2-8-0:amd64` extracted next to it | works | `rg -l -i virtio /usr/share/doc /usr/share/man`: 80 ms |
| xz 5.8.1 amd64 (`xz -T1 -1` of 67 MB of base64 text) | works with `BOX64_EMULATED_LIBS=liblzma.so.5` | 18.9 s, against 9.8 s for the guest's own arm64 xz: about half the speed. Same output, which decompresses to the input |
| xz 5.8.1 amd64, as is | broken (box64) | box64 0.3.4's liblzma wrapper lacks newer functions (`lzma_stream_decoder_mt`, `lzma_filters_free` and others), and xz aborts; forcing the x86_64 liblzma fixes it |
| jq 1.7.1 amd64, with `libjq1:amd64` and `libonig5:amd64` | broken (box64) | box64 0.3.4's libm wrapper lacks `drem`, `gamma`, `significand` and `scalb`, which libjq uses; preferring the x86_64 libm (`BOX64_EMULATED_LIBS` or `BOX64_PREFER_EMULATED`) does not help, as that libm needs glibc internals box64's libc does not export. A newer box64 may have them |

How the amd64 programs were fetched, without installing them as packages:

```sh
sudo dpkg --add-architecture amd64 && sudo apt-get update
apt-get download hello:amd64 ripgrep:amd64 libpcre2-8-0:amd64
for d in *.deb; do dpkg-deb -x "$d" root; done
BOX64_LD_LIBRARY_PATH=$PWD/root/usr/lib/x86_64-linux-gnu ./root/usr/bin/rg --version
```

`dpkg --add-architecture amd64` is a change to the guest that `x86-setup` does not make; the setup itself needs no
amd64 package lists. Installing amd64 packages with `apt install foo:amd64` also works on Debian once the
architecture is added, and puts their libraries where box64 looks.

## Not tried

- FEX-Emu at all: there was no Ubuntu guest. The PPA's key, series (22.04 to 26.10) and package names were read off
  its Launchpad page on 2026-12-18; the setup path is written, not run.
- Programs with a window (box64's SDL, OpenGL and Vulkan wrappers would take the guest's virgl and Venus drivers),
  Steam, Wine.
- A guest with 16 KiB pages (notvm's guests have whichever page size their kernel was built with; Debian's is 4 KiB).
  box64 and FEX are built for 4 KiB, and the script warns otherwise.
- A button in the app: this is the command line only for now.
