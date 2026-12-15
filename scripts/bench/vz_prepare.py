#!/usr/bin/env python3
"""Prepare a run of the graphics benchmark under Apple's Virtualization.framework (called by scripts/bench-gpu.sh --vz).

    vz_prepare.py <disk clone> <work dir> <shared dir> <cpus> <MiB>

Takes the kernel and initramfs out of the disk's EFI partition (needs mtools), builds and signs scripts/bench/vzrun.swift
with the virtualization entitlement (needs swiftc, which comes with the Xcode tools), and writes <work dir>/run.sh.
"""
import os, struct, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    disk, work, share, cpus, memory = sys.argv[1:6]
    with open(disk, "rb") as f:
        f.seek(1024)
        first = struct.unpack_from("<Q", f.read(128), 32)[0]
    for name in ("Image", "initramfs-linux.img"):
        subprocess.run(["mcopy", "-n", "-i", f"{disk}@@{first * 512}", f"::{name}", work], check=True)
    vzrun = os.path.join(work, "vzrun")
    subprocess.run(["swiftc", "-O", "-o", vzrun, os.path.join(HERE, "vzrun.swift")], check=True)
    plist = os.path.join(work, "vz.plist")
    with open(plist, "w") as f:
        f.write('<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
                "<key>com.apple.security.virtualization</key><true/></dict></plist>")
    subprocess.run(["codesign", "--force", "--sign", "-", "--entitlements", plist, vzrun], check=True,
                   capture_output=True)
    with open(os.path.join(work, "run.sh"), "w") as f:
        f.write(f"#!/bin/sh\nexec '{vzrun}' '{work}/Image' '{work}/initramfs-linux.img' '{disk}' {cpus} {memory} "
                f"'{share}'\n")
    os.chmod(os.path.join(work, "run.sh"), 0o755)


if __name__ == "__main__":
    main()
