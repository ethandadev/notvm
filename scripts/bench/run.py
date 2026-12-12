#!/usr/bin/env python3
"""Run the same Linux, with the same kernel, cores, memory and disk, under notvm and under Apple's
Virtualization.framework, and print what each measures.

    scripts/bench/run.py <disk image> [--rounds 3]

The disk must have an EFI partition first, holding Image and initramfs-linux.img, an ext4 root second, and a root
password of "root" (scripts/make-uefi-disk.py makes such a one). Each run is on a throwaway copy. Needs mtools.
"""
import argparse, importlib.util, os, re, shutil, statistics, struct, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
spec = importlib.util.spec_from_file_location("guest_run", os.path.join(ROOT, "scripts", "guest-run.py"))
guest_run = importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(guest_run)

CPUS, MEMORY = 4, 4096

# Name, unit, whether more is better, command (run in the guest), pattern whose first group is the number.
TESTS = [
    ("SHA-256, one core", "MB/s", True,
     "openssl speed -seconds 3 -bytes 16384 sha256 2>/dev/null | tail -1", r"([\d.]+)k\s*$"),
    ("AES-256-GCM, four cores", "MB/s", True,
     "openssl speed -seconds 3 -bytes 16384 -multi 4 -evp aes-256-gcm 2>/dev/null | tail -1", r"([\d.]+)k\s*$"),
    ("Python loop", "s", False,
     "python3 -c 'import time; t=time.time(); sum(i*i for i in range(30000000)); print(\"took\", time.time()-t)'",
     r"took ([\d.]+)"),
    ("2000 process starts", "s", False,
     "s=$(date +%s.%N); for i in $(seq 2000); do /bin/true; done; "
     "python3 -c \"print('took', $(date +%s.%N)-$s)\"", r"took ([\d.]+)"),
    ("Disk write, 1 GiB", "MB/s", True,
     "dd if=/dev/zero of=/root/bench.bin bs=1M count=1024 oflag=direct conv=fsync 2>&1 | tail -1", r"s, ([\d.]+) ([GM])B/s"),
    ("Disk read, 1 GiB", "MB/s", True,
     "echo 3 > /proc/sys/vm/drop_caches; dd if=/root/bench.bin of=/dev/null bs=1M iflag=direct 2>&1 | tail -1",
     r"s, ([\d.]+) ([GM])B/s"),
    ("Disk reads of 4 KiB, one at a time", "per second", True,
     "python3 -c 'exec(\"import os,mmap,random,time\\nf=os.open(\\\"/root/bench.bin\\\",os.O_RDONLY|os.O_DIRECT)\\n"
     "b=mmap.mmap(-1,4096)\\nn=0\\nt=time.time()\\nwhile time.time()-t<3:\\n os.preadv(f,[b],random.randrange(262144)*4096)\\n"
     " n+=1\\nprint(\\\"rate\\\",n/(time.time()-t))\")'", r"rate ([\d.]+)"),
    ("4 KiB writes, each flushed", "per second", True,
     "python3 -c 'exec(\"import os,time\\nf=os.open(\\\"/root/sync.bin\\\",os.O_WRONLY|os.O_CREAT)\\n"
     "n=0\\nt=time.time()\\nwhile time.time()-t<3:\\n os.pwrite(f,bytes(4096),(n%1000)*4096)\\n os.fdatasync(f)\\n"
     " n+=1\\nprint(\\\"flushed\\\",n/(time.time()-t))\")'", r"flushed ([\d.]+)"),
    ("The disk says it has a write cache", "1 = yes", True,
     "grep -c 'write back' /sys/block/nvme0n1/queue/write_cache", r"^\s*(\d)"),
]


def kernel_files(disk, into):
    """Copy the kernel and initramfs out of the disk's EFI partition."""
    with open(disk, "rb") as f:
        f.seek(1024)
        first = struct.unpack_from("<Q", f.read(128), 32)[0]
    for name in ("Image", "initramfs-linux.img"):
        subprocess.run(["mcopy", "-n", "-i", f"{disk}@@{first * 512}", f"::{name}", into], check=True)
    return os.path.join(into, "Image"), os.path.join(into, "initramfs-linux.img")


def one_run(command, work):
    """Boot with `command`, measure, shut down. Returns {test: number}."""
    script = os.path.join(work, "run.sh")
    with open(script, "w") as f:
        f.write("#!/bin/sh\nexec " + " ".join(f"'{word}'" for word in command) + "\n")
    os.chmod(script, 0o755)
    started = time.time()
    guest = guest_run.Guest(script)
    results = {}
    try:
        if not guest.wait(rb"login: ", 120):
            sys.exit("no login prompt:\n" + guest.buf[-2000:].decode(errors="replace"))
        results["Start to login prompt"] = time.time() - started
        guest.pos = 0
        if not guest.login():
            sys.exit("cannot log in")
        for name, unit, _, line, pattern in TESTS:
            output = guest.run(line, timeout=180) or ""
            found = re.search(pattern, output.strip(), re.MULTILINE)
            if not found:
                print(f"  {name}: no result: {output.strip()[-300:]}", file=sys.stderr)
                continue
            value = float(found.group(1))
            if "openssl" in line:
                value /= 1000  # thousands of bytes a second
            elif unit == "MB/s" and found.group(2) == "G":
                value *= 1000
            results[name] = value
    finally:
        guest.close()
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("disk")
    parser.add_argument("--rounds", type=int, default=3)
    options = parser.parse_args()
    if subprocess.run(["pgrep", "-x", "notvm"], capture_output=True).returncode == 0:
        sys.exit("notvm is already running; stop it first so that it does not skew the numbers")

    with tempfile.TemporaryDirectory(dir=os.path.dirname(os.path.abspath(options.disk))) as work:
        kernel, initrd = kernel_files(options.disk, work)
        vzrun = os.path.join(work, "vzrun")
        subprocess.run(["swiftc", "-O", "-o", vzrun, os.path.join(HERE, "vzrun.swift")], check=True)
        entitlement = os.path.join(work, "vz.plist")
        with open(entitlement, "w") as f:
            f.write('<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
                    "<key>com.apple.security.virtualization</key><true/></dict></plist>")
        subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements", entitlement, vzrun], check=True)

        copy = os.path.join(work, "disk.img")
        # A copy of the build, signed here, so that a fresh `cargo build` can be measured as it is.
        notvm = os.path.join(work, "notvm")
        shutil.copy(os.path.join(ROOT, "target", "release", "notvm"), notvm)
        subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements",
                        os.path.join(ROOT, "entitlements.plist"), notvm], check=True, capture_output=True)
        commands = {
            # The same kernel and command line, without firmware, as the other one.
            "notvm": [notvm, "--kernel", kernel, "--initrd", initrd, "--cmdline", "console=ttyAMA0 root=/dev/nvme0n1p2 rw",
                      "--disk", copy, "--cpus", str(CPUS), "--mem", str(MEMORY), "--no-net", "--no-usb", "--no-audio"],
            "Virtualization.framework": [vzrun, kernel, initrd, copy, str(CPUS), str(MEMORY)],
        }
        measured = {name: [] for name in commands}
        for round_ in range(options.rounds):
            for name, command in commands.items():
                subprocess.run(["cp", "-c", options.disk, copy], check=True)
                print(f"round {round_ + 1}: {name}", file=sys.stderr)
                measured[name].append(one_run(command, work))
                for leftover in (copy + ".nvram", copy + ".tpm"):
                    if os.path.exists(leftover):
                        os.remove(leftover)

        print(f"\n{CPUS} cores, {MEMORY} MiB, median of {options.rounds}\n")
        print("| Test | notvm | Virtualization.framework | notvm is |")
        print("|---|---|---|---|")
        rows = [("Start to login prompt", "s", False)] + [(t[0], t[1], t[2]) for t in TESTS]
        for test, unit, more in rows:
            values = [[r[test] for r in measured[n] if test in r] for n in commands]
            if not all(values):
                continue
            ours, theirs = (statistics.median(v) for v in values)
            better = ours / theirs if more else theirs / ours
            shown = lambda v: f"{v:,.2f}" if v < 100 else f"{v:,.0f}"
            print(f"| {test} ({unit}) | {shown(ours)} | {shown(theirs)} | {better:.2f}× |")


if __name__ == "__main__":
    main()
