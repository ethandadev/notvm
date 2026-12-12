#!/usr/bin/env python3
"""Download the official arm64 cloud image of a distribution, check it, and turn it into a raw disk for notvm.

    ./scripts/fetch-distro.py debian|ubuntu [--size 20G]

The disk is written to artifacts/<name>.img (sparse: only what is used takes space) and is never overwritten.
"""
import argparse
import hashlib
import os
import struct
import sys
import urllib.request
import zlib

IMAGES = {
    # name: (directory, file, checksum list, hash)
    "debian": ("https://cloud.debian.org/images/cloud/trixie/latest/",
               "debian-13-nocloud-arm64.qcow2", "SHA512SUMS", "sha512"),
    "ubuntu": ("https://cloud-images.ubuntu.com/resolute/current/",
               "resolute-server-cloudimg-arm64.img", "SHA256SUMS", "sha256"),
}

OFFSET = 0x00FF_FFFF_FFFF_FE00
COMPRESSED = 1 << 62
ZERO = 1


def download(url, path, expected, algorithm):
    if not os.path.exists(path):
        print(f"downloading {url}")
        urllib.request.urlretrieve(url, path + ".part")
        os.rename(path + ".part", path)
    digest = hashlib.new(algorithm)
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            digest.update(chunk)
    if digest.hexdigest() != expected:
        sys.exit(f"{path} does not have the published checksum; delete it and run this again")


def convert(source, target, size):
    """Write the contents of a qcow2 image (without backing file or encryption) to a sparse raw file."""
    with open(source, "rb") as src, open(target, "xb") as out:
        head = src.read(112)
        magic, version, backing, _, cluster_bits, virtual, crypt, l1_size, l1_offset = struct.unpack_from(
            ">4sIQIIQIIQ", head)
        if magic != b"QFI\xfb" or version not in (2, 3) or backing or crypt:
            sys.exit(f"{source} is not a qcow2 image this script can read")
        if version == 3 and len(head) > 104 and struct.unpack_from(">I", head, 100)[0] > 104 and head[104] != 0:
            sys.exit(f"{source} uses a compression this script cannot read")
        cluster = 1 << cluster_bits
        shift = 62 - (cluster_bits - 8)
        out.truncate(max(size, virtual))
        src.seek(l1_offset)
        l1 = struct.unpack(f">{l1_size}Q", src.read(l1_size * 8))
        for i, l1_entry in enumerate(l1):
            if not l1_entry & OFFSET:
                continue
            src.seek(l1_entry & OFFSET)
            l2 = struct.unpack(f">{cluster // 8}Q", src.read(cluster))
            for j, entry in enumerate(l2):
                if entry & COMPRESSED:
                    start = entry & ((1 << shift) - 1)
                    sectors = ((entry >> shift) & ((1 << (62 - shift)) - 1)) + 1
                    src.seek(start)
                    data = zlib.decompressobj(-12).decompress(src.read(sectors * 512 - start % 512), cluster)
                elif entry & OFFSET and not entry & ZERO:
                    src.seek(entry & OFFSET)
                    data = src.read(cluster)
                else:
                    continue
                if data.count(0) != len(data):
                    out.seek((i * (cluster // 8) + j) * cluster)
                    out.write(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("distro", choices=IMAGES)
    parser.add_argument("--size", default="20G", help="size of the disk, which the guest grows into")
    args = parser.parse_args()
    size = int(args.size.rstrip("G")) << 30

    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "artifacts")
    os.makedirs(root, exist_ok=True)
    base, name, sums, algorithm = IMAGES[args.distro]
    target = os.path.join(root, f"{args.distro}.img")
    if os.path.exists(target):
        sys.exit(f"{target} exists; delete it to start over")
    with urllib.request.urlopen(base + sums) as response:
        published = dict(line.split()[::-1] for line in response.read().decode().splitlines())
    expected = published.get(name) or published.get("*" + name)
    if not expected:
        sys.exit(f"{sums} does not list {name}")
    source = os.path.join(root, name)
    download(base + name, source, expected, algorithm)
    # Under another name until it is whole, so that a run that stops half way can be run again.
    part = target + ".part"
    if os.path.exists(part):
        os.remove(part)
    try:
        convert(source, part, size)
        os.rename(part, target)
    finally:
        if os.path.exists(part):
            os.remove(part)
    print(f"wrote {target}")


if __name__ == "__main__":
    main()
