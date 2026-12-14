#!/usr/bin/env python3
"""Writes the .DS_Store of the disk image's window, for scripts/make-dmg.sh.

    dmg-ds-store.py <mounted volume> --window <width> <height> --icon <name> <x> <y> [--icon …] --background <file>

The .DS_Store is where the Finder keeps how a folder's window looks: its size, what it shows, the picture behind it and
where each icon is. The file format is the Finder's own, not published by Apple; this follows what the ds_store and
mac_alias projects document of it. Positions are of the middle of an icon, in points from the top left of the window.
Only the standard library is needed.
"""

import argparse
import os
import plistlib
import struct
import subprocess
import time

# The name the image is mounted under when someone opens it, whatever it is mounted on while it is made.
MOUNT_POINT = "/Volumes/notvm"
# How much of the window's height the title bar takes, on the newest macOS. Older ones take less, and show a little
# more of the picture, which goes on below the window for that.
TITLE_BAR = 32
# Seconds from 1904, where the Mac's old clock starts, to 1970.
MAC_EPOCH = 2082844800
PAGE = 0x1000


def alias(volume, file):
    """An Alias Manager record (version 2) of a file on the volume, which is how the Finder finds the picture."""
    info = plistlib.loads(subprocess.check_output(["diskutil", "info", "-plist", volume]))
    volume_name = info["VolumeName"]
    volume_created = os.stat(volume).st_birthtime
    relative = os.path.relpath(file, volume)
    parts = relative.split(os.sep)
    target = os.stat(file)
    # The numbers of the folders the file is in, the nearest first, up to but not including the volume's top.
    parents = [os.stat(os.path.join(volume, *parts[:n])).st_ino for n in range(len(parts) - 1, 0, -1)]
    parent = parents[0] if parents else 2  # 2 is the top of every HFS+ volume
    name = parts[-1]

    # The old clock's dates are in local time, as the Alias Manager writes them; the finer ones (16 and 17) are not.
    def local(seconds):
        return int(seconds) + time.localtime(seconds).tm_gmtoff + MAC_EPOCH

    def pascal(text, size):
        data = text.encode("utf-8")
        if len(data) > size - 1:
            raise SystemExit(f"dmg-ds-store: the name {text!r} is too long for an alias")
        return struct.pack(f"{size}p", data)

    def unicode(text):
        data = text.encode("utf-16-be")
        return struct.pack(">H", len(data) // 2) + data

    def tag(number, data):
        return struct.pack(">hH", number, len(data)) + data + b"\0" * (len(data) % 2)

    body = struct.pack(
        ">h28sI2shI64sII4s4shhI2s10s",
        0,  # a file
        pascal(volume_name, 28),
        local(volume_created),
        b"H+",  # HFS+
        5,  # a disk that can be ejected
        parent,
        pascal(name, 64),
        target.st_ino,
        local(target.st_birthtime),
        b"\0" * 4,
        b"\0" * 4,
        -1,
        -1,
        0,
        b"\0" * 2,
        b"\0" * 10,
    )
    if parents:
        body += tag(0, parts[-2].encode("utf-8"))
        body += tag(1, b"".join(struct.pack(">I", number) for number in parents))
    body += tag(2, (volume_name + ":" + ":\0".join(parts)).encode("utf-8"))
    body += tag(14, unicode(name))
    body += tag(15, unicode(volume_name))
    body += tag(16, struct.pack(">Q", int((volume_created + MAC_EPOCH) * 65536)))
    body += tag(17, struct.pack(">Q", int((target.st_birthtime + MAC_EPOCH) * 65536)))
    body += tag(18, ("/" + "/".join(parts)).encode("utf-8"))
    body += tag(19, MOUNT_POINT.encode("utf-8"))
    body += struct.pack(">hH", -1, 0)
    # Who made it (nobody in particular), how long the whole record is, and the version.
    return struct.pack(">4sHH", b"\0" * 4, 8 + len(body), 2) + body


def blob(value):
    data = plistlib.dumps(value, fmt=plistlib.FMT_BINARY)
    return b"blob" + struct.pack(">I", len(data)) + data


def record(name, code, value):
    encoded = name.encode("utf-16-be")
    return struct.pack(">I", len(encoded) // 2) + encoded + code + value


def records(width, height, icons, background):
    window = {
        "ContainerShowSidebar": False,
        "ShowPathbar": False,
        "ShowSidebar": False,
        "ShowStatusBar": False,
        "ShowTabView": False,
        "ShowToolbar": False,
        "SidebarWidth": 0,
        # Where on the screen, counted from its bottom left, and how big with the title bar.
        "WindowBounds": "{{200, 200}, {%d, %d}}" % (width, height + TITLE_BAR),
    }
    view = {
        "viewOptionsVersion": 1,
        "arrangeBy": "none",
        "iconSize": 128.0,
        "textSize": 13.0,
        "labelOnBottom": True,
        "showIconPreview": True,
        "showItemInfo": False,
        "gridSpacing": 100.0,
        "gridOffsetX": 0.0,
        "gridOffsetY": 0.0,
        "scrollPositionX": 0.0,
        "scrollPositionY": 0.0,
        "backgroundType": 2,  # a picture
        "backgroundImageAlias": background,
        "backgroundColorRed": 1.0,
        "backgroundColorGreen": 1.0,
        "backgroundColorBlue": 1.0,
    }
    # (name, what) pairs, in the order the tree needs: by name without regard to case, then by what.
    entries = [
        (".", b"bwsp", blob(window)),
        (".", b"icvl", b"typeicnv"),
        (".", b"icvp", blob(view)),
        (".", b"vSrn", b"long" + struct.pack(">I", 1)),
        (".", b"vstl", b"typeicnv"),
    ]
    for name, x, y in icons:
        place = struct.pack(">IIII", x, y, 0xFFFFFFFF, 0xFFFF0000)
        entries.append((name, b"Iloc", b"blob" + struct.pack(">I", len(place)) + place))
    entries.sort(key=lambda entry: (entry[0].lower(), entry[1]))
    return [record(*entry) for entry in entries]


class Buddy:
    """The store's space: blocks whose sizes are powers of two, each at a multiple of its size. An address is the offset
    with the size's power of two in its low five bits. Offsets count from the file's fifth byte."""

    def __init__(self):
        self.free = [[] for _ in range(32)]
        self.free[31].append(0)

    def allocate(self, size):
        power = max(5, (size - 1).bit_length())
        split = next(n for n in range(power, 32) if self.free[n])
        offset = self.free[split].pop(0)
        while split > power:
            split -= 1
            self.free[split].append(offset + (1 << split))
            self.free[split].sort()
        return offset | power


def store(entries):
    """The bytes of a .DS_Store with these records, all in the one leaf of its tree."""
    leaf = struct.pack(">II", 0, len(entries)) + b"".join(entries)
    if len(leaf) > PAGE:
        raise SystemExit("dmg-ds-store: the records no longer fit in one page of the tree")
    buddy = Buddy()
    buddy.allocate(32)  # the header
    # Blocks are known by number. 0 is the list of blocks itself, 1 the tree's description, 2 its one leaf.
    tree = buddy.allocate(20)
    root = buddy.allocate(2048)
    node = buddy.allocate(PAGE)
    blocks = [root, tree, node]

    listing = struct.pack(">II", len(blocks), 0)
    listing += struct.pack(">256I", *blocks, *[0] * (256 - len(blocks)))
    listing += struct.pack(">IB4sI", 1, 4, b"DSDB", 1)  # one named block: the tree, number 1
    for offsets in buddy.free:
        listing += struct.pack(f">{len(offsets) + 1}I", len(offsets), *offsets)
    if len(listing) > 2048:
        raise SystemExit("dmg-ds-store: the list of blocks no longer fits")

    def place(address):
        return address & ~0x1F, 1 << (address & 0x1F)

    space = bytearray(max(offset + size for offset, size in map(place, blocks)))

    def put(address, data):
        offset, size = place(address)
        assert len(data) <= size
        space[offset : offset + len(data)] = data

    root_offset, root_size = place(root)
    space[0:16] = struct.pack(">4sIII", b"Bud1", root_offset, root_size, root_offset)
    put(root, listing)
    # The leaf's number, how deep the tree goes below its top, how many records, how many nodes, the size of a page.
    put(tree, struct.pack(">IIIII", 2, 0, len(entries), 1, PAGE))
    put(node, leaf)
    return struct.pack(">I", 1) + bytes(space)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("volume")
    parser.add_argument("--window", nargs=2, type=int, required=True, metavar=("WIDTH", "HEIGHT"))
    parser.add_argument("--icon", nargs=3, action="append", required=True, metavar=("NAME", "X", "Y"))
    parser.add_argument("--background", required=True, help="the picture, a file on the volume")
    args = parser.parse_args()
    volume = os.path.realpath(args.volume)
    icons = [(name, int(x), int(y)) for name, x, y in args.icon]
    entries = records(*args.window, icons, alias(volume, os.path.realpath(args.background)))
    with open(os.path.join(volume, ".DS_Store"), "wb") as file:
        file.write(store(entries))


if __name__ == "__main__":
    main()
