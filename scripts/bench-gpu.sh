#!/bin/sh
# Graphics benchmark: boots a CLONE of a Linux disk headless (no window), runs the OpenGL ES frame-loop benchmark
# (scripts/bench/egl_bench.py) and, if the image has them, glmark2, vkmark and vulkaninfo inside it, and prints a table.
# See bench/README.md. The disk you give is only read: it is cloned with `cp -c` (APFS, no copy of the data) and the
# clone is deleted at the end. Nothing is installed in the guest and nothing is downloaded.
#
#   scripts/bench-gpu.sh --image artifacts/arch-uefi.img --test-image [options]
#
#   --image FILE      the disk to clone (a GPT disk with an EFI partition, as scripts/make-uefi-disk.py makes)
#   --test-image      you say that this is the project's test image, whose root password is the one
#                     scripts/guest-run.py types ("root"). Without it nothing is booted: the script never types a
#                     password for an image it was not told about, and cannot log in to one it does not know.
#   --bin FILE        the notvm program (default target/release/notvm); a copy is signed for the hypervisor
#   --firmware FILE   default artifacts/notvm-efi.fd, else the one in /Applications/notvm.app
#   --work DIR        where the clone goes (default a new directory under $TMPDIR)
#   --rounds N        times the benchmark runs in the one boot (default 3; the table shows the median)
#   --cpus N, --mem MiB   the guest's size (defaults 4 and 4096)
#   --vulkan          also start with Vulkan (NOTVM_VULKAN=1; needs the library built by scripts/build-virgl.sh via
#                     NOTVM_VIRGL_LIBRARY, and VK_DRIVER_FILES; both are passed through if set)
#   --tools           also run glmark2, vkmark and vulkaninfo if the image has them
#   --label TEXT      a heading for the table
#   --extra "ARGS"    more options for notvm, e.g. --extra "--timings" (its exit counters follow the table)
#   --vz              run the same benchmark under Apple's Virtualization.framework instead (a 2D virtio-gpu, so the
#                     guest draws with its CPU); needs swiftc and mtools
#   --force           run even though a notvm is already running (its load skews the numbers; it is never stopped)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
image="" test_image=0 bin="$root/target/release/notvm" firmware="" work="" rounds=3 cpus=4 mem=4096
vulkan=0 tools=0 label="" extra="" force=0 vz=0
while [ $# -gt 0 ]; do
  case $1 in
    --image) image=$2; shift 2 ;;
    --test-image) test_image=1; shift ;;
    --bin) bin=$2; shift 2 ;;
    --firmware) firmware=$2; shift 2 ;;
    --work) work=$2; shift 2 ;;
    --rounds) rounds=$2; shift 2 ;;
    --cpus) cpus=$2; shift 2 ;;
    --mem) mem=$2; shift 2 ;;
    --vulkan) vulkan=1; shift ;;
    --tools) tools=1; shift ;;
    --label) label=$2; shift 2 ;;
    --extra) extra=$2; shift 2 ;;
    --vz) vz=1; shift ;;
    --force) force=1; shift ;;
    -h|--help) sed -n '2,/^set -eu/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "bench-gpu.sh: unknown option $1" >&2; exit 2 ;;
  esac
done
[ -n "$image" ] || { echo "bench-gpu.sh: --image is needed (see --help)" >&2; exit 2; }
[ -f "$image" ] || { echo "bench-gpu.sh: no such disk: $image" >&2; exit 2; }
if [ "$test_image" != 1 ]; then
  echo "bench-gpu.sh: not booting: it logs in as root with the project's test password, so say with --test-image that" >&2
  echo "this disk is the project's own. For any other disk (one with a password of yours) this script cannot log in." >&2
  exit 2
fi
[ -x "$bin" ] || { echo "bench-gpu.sh: $bin is not built (cargo build --release)" >&2; exit 2; }
if [ -z "$firmware" ]; then
  for f in "$root/artifacts/notvm-efi.fd" /Applications/notvm.app/Contents/Resources/notvm-efi.fd; do
    [ -f "$f" ] && firmware=$f && break
  done
fi
[ -n "$firmware" ] && [ -f "$firmware" ] || { echo "bench-gpu.sh: no firmware (--firmware)" >&2; exit 2; }
if pgrep -x notvm >/dev/null && [ "$force" != 1 ]; then
  echo "bench-gpu.sh: a notvm is running, which would skew the numbers. Stop it yourself or pass --force." >&2
  exit 3
fi

work=${work:-$(mktemp -d "${TMPDIR:-/tmp}/notvm-bench.XXXXXX")}
mkdir -p "$work/share"
cleanup() {
  rm -rf "$work/clone.img" "$work/clone.img."* "$work/notvm" "$work/share" "$work/run.sh" "$work/vzrun" "$work/vz.plist" \
    "$work/Image" "$work/initramfs-linux.img"
}
trap cleanup EXIT INT TERM

cp -c "$image" "$work/clone.img"
cp "$bin" "$work/notvm"
codesign --force --sign - --entitlements "$root/entitlements.plist" "$work/notvm" >/dev/null 2>&1
cp "$here/bench/egl_bench.py" "$work/share/"

if [ "$vz" = 1 ]; then
  python3 -I "$here/bench/vz_prepare.py" "$work/clone.img" "$work" "$work/share" "$cpus" "$mem"
else
  {
    echo "#!/bin/sh"
    echo "export NOTVM_3D=1"
    if [ "$vulkan" = 1 ]; then
      echo "export NOTVM_VULKAN=1"
      [ -n "${NOTVM_VIRGL_LIBRARY:-}" ] && echo "export NOTVM_VIRGL_LIBRARY='$NOTVM_VIRGL_LIBRARY'"
      [ -n "${VK_DRIVER_FILES:-}" ] && echo "export VK_DRIVER_FILES='$VK_DRIVER_FILES'"
    fi
    # No --window: it never opens one. --disposable keeps the guest's writes out of even the clone.
    echo "exec '$work/notvm' --firmware '$firmware' --disk '$work/clone.img' --disposable --cpus $cpus --mem $mem \\"
    echo "  --gpu --no-audio --share '$work/share' $extra"
  } > "$work/run.sh"
  chmod +x "$work/run.sh"
fi

options="--rounds $rounds"
[ "$tools" = 1 ] && options="$options --tools"
[ "$vulkan" = 1 ] && options="$options --vulkan"
NOTVM_BENCH_CPUS=$cpus python3 -I "$here/bench/gpu_guest.py" "$work/run.sh" $options --label "$label"
