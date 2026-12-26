# x86 Linux programs in an arm64 guest

notvm runs arm64 guests only. An x86_64 Linux program can still run in one through a user-space emulator, box64 or
FEX-Emu, which translates its instructions as it goes. `notvm guest x86-setup` installs one of them in a running Linux
machine over ssh and registers it with the kernel's binfmt_misc, so that an x86_64 program then starts by its name like
any other. Nothing is installed in a guest unless you run this and say yes.
In the app it is Machine > Run x86-64 Programs…, for a Linux machine that is running.

What works, as tried: box64 on Debian 13 (2026-12-18) and on Ubuntu 24.04 (2026-12-26), FEX-Emu on Ubuntu 24.04
(2026-12-26). Ubuntu 24.04's box64 is old and runs few of the programs below; there, use FEX. The timings are single
runs, not benchmarks.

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
| box64 (default) | the distribution's own archive: Debian 13 has box64 0.3.4 in main; Ubuntu 24.04's universe has 0.2.6 | `box64` and the x86_64 C and C++ runtime as Debian's `*-amd64-cross` packages (no multiarch); about 30 MB. The package's `/usr/lib/binfmt.d/box64.conf` registers it |
| FEX-Emu | FEX's Ubuntu PPA (`ppa:fex-emu/fex`), added with its signing key pinned by fingerprint (`EDB98BFE8A2310DC9C4A376E76DBFEBEA206F5AC`) | `fex-emu-armv8.4`, `-armv8.2` or `-armv8.0`, whichever the processor's features allow (Apple's cores get 8.4), and `fex-emu-binfmt64`, which registers it. The emulator's package depends on Qt, GTK and zenity |
| FEX root file system (`--rootfs`) | FEX's own `FEXRootFSFetcher` | an x86_64 Ubuntu image in `~/.local/share/fex-emu` (a download of about 500 MB for Ubuntu 24.04), which FEX checks against the hash in its own list; that hash is FEX's, not pinned by notvm |

Only signed apt packages are installed. If the guest's sources have no box64 (an older Debian, another distribution),
the script stops and says so; it does not download box64 from GitHub instead. FEX is not packaged for Debian, and the
PPA's packages are built against Ubuntu's libraries, so `--engine fex` refuses a guest that is not Ubuntu.
`fex-emu-binfmt64` conflicts with `qemu-user-static`; where that is installed the set-up stops and leaves it. A set-up of FEX that fails in apt takes the PPA and its key off again, so that the guest's own `apt-get update` still works.

With both box64 and FEX set up, an x86_64 program started by its name runs under the one registered last. Name the one
you want to be sure: `box64 ./program` or `FEX ./program`.

box64 runs x86_64 programs against the guest's own arm64 libraries where it has a wrapper for them (libc, libm,
libstdc++, zlib, liblzma, SDL, OpenGL, Vulkan and many more), and runs an x86_64 copy of any other library the program
needs. Those x86_64 libraries are yours to provide: extract them from the amd64 packages (below), or point
`BOX64_LD_LIBRARY_PATH` at them. FEX instead runs the whole program, libraries and all, as x86_64 code from its root
file system, which is why it needs one.

## box64 on Debian 13, 2026-12-18

Debian 13 lab machine, kernel 6.12.121, 4 KiB pages, 2 vCPUs and 4 GiB, headless; host an M3 Max on macOS 26; notvm
0.8.0 from a checkout of that day.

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

## FEX and box64 on Ubuntu 24.04, 2026-12-26

Ubuntu 24.04 arm64, kernel 6.8.0, 4 KiB pages, 2 vCPUs and 2 GiB, headless, on notvm 1.0.0. FEX-Emu 2612.1 from the
PPA and box64 0.2.6 from universe, both installed, checked and removed again with `x86-setup`. The programs are Ubuntu's
amd64 packages, extracted into one directory, which was FEX's root file system (`FEX_ROOTFS=$PWD/root`) and box64's
library path (`BOX64_LD_LIBRARY_PATH=$PWD/root/usr/lib/x86_64-linux-gnu`). Each was started as `FEX program` or
`box64 program`.

| Program | FEX | box64 |
|---|---|---|
| the built-in test program (by its name) | works | works |
| GNU `hello` 2.10 | works | broken: symbol `error` not found, and it exits 0 all the same |
| ripgrep 14.1.0: `--version`, and a search | works (search 90 ms) | works (search 50 ms) |
| jq 1.7.1, adding up 100 000 numbers | works (90 ms) | broken: symbol `drem` not found |
| xz 5.4.5, `-T1 -1` of 68 MB of base64 text (the guest's own arm64 xz: 9.7 s) | works, 15.4 s, and the output decompresses to the input | broken as is (`lzma_index_stream_count` not found, segmentation fault); with `BOX64_EMULATED_LIBS=liblzma.so.5` it runs, 17.1 s |

## Not tried

- FEX's own root file system. `FEXRootFSFetcher` started fetching it (501 MB) and was stopped, at this line's speed; its
  unpacking, and a program run from it, have not been seen.
- Programs with a window (box64's and FEX's OpenGL and Vulkan would take the guest's virgl and Venus drivers), Steam,
  Wine, 32-bit x86 programs (`fex-emu-binfmt32` is not installed).
- The other Ubuntu releases the PPA has packages for, and a newer box64 than Ubuntu 24.04's.
- A guest with 16 KiB pages (notvm's guests have whichever page size their kernel was built with; Debian's and Ubuntu's
  are 4 KiB). box64 and FEX are built for 4 KiB, and the script warns otherwise.
