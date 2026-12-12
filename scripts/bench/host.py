#!/usr/bin/env python3
"""Run the same measurements on the Mac and in a Linux guest under notvm, and print both.

    scripts/bench/host.py <disk image> [--rounds 3]

The disk is an Arch Linux ARM one with a root password of "root" and a network; a throwaway copy is booted. Needs
the Vulkan SDK (glslc, the loader and headers), KosmicKrisp (`brew install mesa`), and `scripts/build-virgl.sh` done.
"""
import argparse, importlib.util, os, shutil, statistics, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("guest_run", os.path.join(ROOT, "scripts", "guest-run.py"))
guest_run = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guest_run)

CPUS, MEMORY = 4, 4096
DRIVER = "/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json"


def lines(output, into):
    """Add each "name|unit|value|more" line of `output` to `into`."""
    for line in output.splitlines():
        parts = line.strip().split("|")
        if len(parts) == 4:
            into.setdefault((parts[0], parts[1], parts[3] == "1"), []).append(float(parts[2]))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("disk")
    parser.add_argument("--rounds", type=int, default=3)
    options = parser.parse_args()

    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(options.disk))) as work:
        share = os.path.join(work, "share")
        os.mkdir(share)
        for name in ("cpu.c", "gpu.c"):
            shutil.copy(os.path.join(HERE, name), share)
        spirv = os.path.join(share, "gpu.spv")
        subprocess.run(["glslc", "-O", os.path.join(HERE, "gpu.comp"), "-o", spirv], check=True)
        cpu, gpu = os.path.join(work, "cpu"), os.path.join(work, "gpu")
        subprocess.run(["clang", "-O2", "-o", cpu, os.path.join(HERE, "cpu.c")], check=True)
        subprocess.run(["clang", "-O2", "-o", gpu, os.path.join(HERE, "gpu.c"), "-I/usr/local/include",
                        "-L/usr/local/lib", "-lvulkan", "-Wl,-rpath,/usr/local/lib"], check=True)

        copy, notvm = os.path.join(work, "disk.img"), os.path.join(work, "notvm")
        subprocess.run(["cp", "-c", options.disk, copy], check=True)
        shutil.copy(os.path.join(ROOT, "target", "release", "notvm"), notvm)
        subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements",
                        os.path.join(ROOT, "entitlements.plist"), notvm], check=True, capture_output=True)
        run = os.path.join(work, "run.sh")
        with open(run, "w") as f:
            f.write("#!/bin/sh\n"
                    f"export NOTVM_3D=1 NOTVM_VULKAN=1 VK_DRIVER_FILES={DRIVER}\n"
                    f"export NOTVM_VIRGL_LIBRARY='{ROOT}/build/virgl/lib/libvirglrenderer.1.dylib'\n"
                    f"exec '{notvm}' --firmware '{ROOT}/artifacts/notvm-efi.fd' --disk '{copy}' --share '{share}' "
                    f"--cpus {CPUS} --mem {MEMORY} --gpu --no-audio\n")
        os.chmod(run, 0o755)

        mac, guest = {}, {}
        machine = guest_run.Guest(run)
        try:
            if not machine.login():
                sys.exit("cannot log in:\n" + machine.buf[-2000:].decode(errors="replace"))
            ready = machine.run(
                "pacman -Sy --noconfirm --needed clang vulkan-headers vulkan-icd-loader vulkan-virtio >/dev/null 2>&1; "
                "mount -t virtiofs host /mnt && clang -O2 -o /root/cpu /mnt/cpu.c -lpthread && "
                "clang -O2 -o /root/gpu /mnt/gpu.c -lvulkan && echo READY", timeout=900)
            if "READY" not in (ready or ""):
                sys.exit(f"the guest could not build the programs: {ready}")
            for round_ in range(options.rounds):
                print(f"round {round_ + 1}: Mac", file=sys.stderr)
                environment = dict(os.environ, VK_DRIVER_FILES=DRIVER)
                lines(subprocess.run([cpu, work], check=True, capture_output=True, text=True).stdout, mac)
                lines(subprocess.run([gpu, spirv], check=True, capture_output=True, text=True, env=environment).stdout,
                      mac)
                print(f"round {round_ + 1}: notvm", file=sys.stderr)
                lines(machine.run("sync; /root/cpu /root", timeout=300) or "", guest)
                lines(machine.run("/root/gpu /mnt/gpu.spv 2>/dev/null", timeout=300) or "", guest)
        finally:
            machine.close()

        print(f"\nMedian of {options.rounds}; the guest has {CPUS} cores and {MEMORY} MiB\n")
        print("| Test | Mac | notvm | notvm reaches |")
        print("|---|---|---|---|")
        for key, values in mac.items():
            name, unit, more = key
            if key not in guest:
                print(f"| {name} | | no result | |")
                continue
            a, b = statistics.median(values), statistics.median(guest[key])
            shown = lambda v: f"{v:,.2f}" if v < 100 else f"{v:,.0f}"
            print(f"| {name} | {shown(a)} {unit} | {shown(b)} {unit} | {100 * (b / a if more else a / b):.0f}% |")
        print("\nSpread (lowest to highest):")
        for key, values in mac.items():
            other = guest.get(key, [0])
            print(f"  {key[0]}: Mac {min(values):g} to {max(values):g}, notvm {min(other):g} to {max(other):g}")


if __name__ == "__main__":
    main()
