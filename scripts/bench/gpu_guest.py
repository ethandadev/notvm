#!/usr/bin/env python3
"""Boot a Linux guest, run the graphics benchmarks inside it, print a table. Called by scripts/bench-gpu.sh.

    gpu_guest.py <run script> [--rounds 3] [--tools] [--vulkan] [--label text]

`run script` starts the machine (headless) and execs notvm. The guest is logged into as root through the serial
console with the project's own test login (scripts/guest-run.py), so the image has to be one of the project's. What is
run, in the order it is tried: scripts/bench/egl_bench.py (needs only Python and Mesa, which the project's Arch image
has), and with --tools whichever of glmark2, vkmark and vulkaninfo the image has installed. Nothing is installed or
downloaded. Programs the image does not have are listed as "not installed".
"""
import argparse, importlib.util, os, re, statistics, sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("guest_run", os.path.join(ROOT, "scripts", "guest-run.py"))
guest_run = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guest_run)


def parse_bench(output, into):
    """Add each `name|unit|value|more` line the benchmark prints to `into`."""
    for line in output.splitlines():
        parts = line.strip().split("|")
        if len(parts) == 4:
            try:
                into.setdefault((parts[0], parts[1]), []).append(float(parts[2]))
            except ValueError:
                pass


def lines_of(output):
    """The lines of a command's output that are not the shell's prompt."""
    return [line.strip() for line in output.splitlines() if line.strip() and not line.startswith("[root@")]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("run_script")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--tools", action="store_true", help="also run glmark2, vkmark and vulkaninfo if installed")
    parser.add_argument("--vulkan", action="store_true", help="the machine was started with Vulkan on")
    parser.add_argument("--label", default="")
    options = parser.parse_args()

    results, extra = {}, []
    machine = guest_run.Guest(options.run_script)
    try:
        if not machine.login():
            sys.exit("cannot log in: the image asks for a password the project's test login does not have.\n"
                     + machine.buf[-1500:].decode(errors="replace"))
        mounted = machine.run("mount -t virtiofs host /mnt && echo MOUNTED", timeout=60) or ""
        if "MOUNTED" not in mounted:
            sys.exit("the shared folder did not mount: " + mounted)
        kernel = (lines_of(machine.run("uname -r", timeout=30) or "") or ["?"])[0]
        renderer = ""
        for _ in range(options.rounds):
            out = machine.run("python3 /mnt/egl_bench.py 3 2>&1", timeout=300) or ""
            parse_bench(out, results)
            found = re.search(r"renderer: (.*)", out)
            renderer = found.group(1).strip() if found else renderer
        if options.tools:
            for tool, command, pattern in [
                ("glmark2 (OpenGL ES 2, off screen, 1280x720)",
                 "which glmark2-es2-drm glmark2-drm glmark2 >/dev/null 2>&1 && "
                 "$(which glmark2-es2-drm || which glmark2-drm || which glmark2) --off-screen -s 1280x720 2>&1 | tail -4",
                 r"glmark2 Score: (\d+)"),
                ("vkmark (headless, 1280x720)",
                 "which vkmark >/dev/null 2>&1 && vkmark --winsys headless -s 1280x720 2>&1 | tail -4",
                 r"vkmark Score: (\d+)"),
                ("vulkaninfo", "which vulkaninfo >/dev/null 2>&1 && vulkaninfo --summary 2>&1 | grep -m2 'deviceName'",
                 r"deviceName\s*=\s*(.*)"),
            ]:
                out = machine.run(command, timeout=600) or ""
                found = re.search(pattern, out)
                extra.append((tool, found.group(1) if found else "not installed, or it did not finish"))
    finally:
        machine.close()
    # With `--timings` the program prints how often the guest left the processor, as it exits.
    stats = [line for line in machine.buf.decode(errors="replace").splitlines() if line.startswith("[stats]")]

    print(f"\n{options.label}\n".strip() if options.label else "")
    print(f"Median of {options.rounds} rounds, {os.environ.get('NOTVM_BENCH_CPUS', '4')} cores, Linux {kernel}, "
          f"OpenGL ES renderer: {renderer or 'none'}")
    print("\n| Scene | Result | Rounds |")
    print("|---|---|---|")
    for (name, unit), values in results.items():
        if name.endswith("slowest tenth"):
            continue
        slow = results.get((name + ", slowest tenth", "ms"), [])
        shown = " ".join(f"{v:,.0f}" for v in values)
        tail = f" (slowest tenth of frames {statistics.median(slow):.2f} ms)" if slow else ""
        print(f"| {name} | {statistics.median(values):,.0f} {unit}{tail} | {shown} |")
    for tool, value in extra:
        print(f"| {tool} | {value} | |")
    if stats:
        print("\n" + "\n".join(stats))


if __name__ == "__main__":
    main()
