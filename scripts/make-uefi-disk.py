#!/usr/bin/env python3
"""Build a UEFI-bootable GPT disk image from the Arch ext4 root.

    scripts/make-uefi-disk.py [--root artifacts/arch.img] [--out artifacts/arch-uefi.img] [--root-size GiB] [--force]

Layout: protective MBR | GPT | p1 ESP (FAT32, 512 MiB) | p2 Linux root (the ext4 image, grown) | backup GPT.
The ESP is laid out like a normal Arch install: systemd-boot (taken from the rootfs tarball) as the
removable-media boot file, a loader entry, the kernel and the initramfs. The root filesystem's fstab mounts the
ESP at /boot, so the guest's own kernel updates are what boots next. Needs `mtools` and, for an ext4 root,
`e2fsprogs` (brew install mtools e2fsprogs). An existing disk is only replaced with --force, as it holds
everything installed in the guest.
Only the Python standard library is used for the GPT.
"""
import argparse, os, shutil, struct, subprocess, tempfile, uuid, zlib

SECTOR = 512
ESP_START = 2048
ESP_SECTORS = 512 * 1024 * 1024 // SECTOR
ESP_TYPE = uuid.UUID("C12A7328-F81F-11D2-BA4B-00A0C93EC93B")
LINUX_TYPE = uuid.UUID("0FC63DAF-8483-4772-8E79-3D69D8477DE4")
ALIGN = 2048  # 1 MiB
FSTAB = "/dev/nvme0n1p2 / ext4 rw,relatime 0 1\n/dev/nvme0n1p1 /boot vfat rw,relatime,umask=0077 0 2\n"


def entry(type_guid, guid, first, last, name):
    return struct.pack("<16s16sQQQ72s", type_guid.bytes_le, guid.bytes_le, first, last, 0, name.encode("utf-16-le"))


def gpt_header(my_lba, alt_lba, first_usable, last_usable, disk_guid, entries_lba, entries_crc):
    h = struct.pack(
        "<8sIIIIQQQQ16sQIII",
        b"EFI PART", 0x00010000, 92, 0, 0, my_lba, alt_lba, first_usable, last_usable,
        disk_guid.bytes_le, entries_lba, 128, 128, entries_crc,
    )
    crc = zlib.crc32(h) & 0xFFFFFFFF
    h = h[:16] + struct.pack("<I", crc) + h[20:]
    return h.ljust(SECTOR, b"\0")


def copy_sparse(src, dst_f, dst_off, chunk=1 << 20):
    """Copy `src` into the open file at an offset, skipping all-zero chunks (keeps the image sparse)."""
    zero = bytes(chunk)
    with open(src, "rb") as f:
        pos = 0
        while True:
            b = f.read(chunk)
            if not b:
                break
            if b != zero[: len(b)]:
                dst_f.seek(dst_off + pos)
                dst_f.write(b)
            pos += len(b)
    return pos


def build_esp(path, loader, kernel, initrd, cmdline, tmp):
    with open(path, "wb") as f:
        f.truncate(ESP_SECTORS * SECTOR)
    mt = lambda *a: subprocess.run(a, check=True, stdout=subprocess.DEVNULL)

    def put(text, dest):
        src = os.path.join(tmp, "file")
        with open(src, "w") as f:
            f.write(text)
        mt("mcopy", "-o", "-i", path, src, dest)

    mt("mformat", "-i", path, "-F", "-T", str(ESP_SECTORS), "-v", "ESP", "::")
    mt("mmd", "-i", path, "::/EFI", "::/EFI/BOOT", "::/EFI/systemd", "::/loader", "::/loader/entries")
    mt("mcopy", "-i", path, loader, "::/EFI/BOOT/BOOTAA64.EFI")
    mt("mcopy", "-i", path, loader, "::/EFI/systemd/systemd-bootaa64.efi")
    mt("mcopy", "-i", path, kernel, "::/Image")
    mt("mcopy", "-i", path, initrd, "::/initramfs-linux.img")
    put("default arch.conf\ntimeout 0\n", "::/loader/loader.conf")
    put(f"title Arch Linux ARM\nlinux /Image\ninitrd /initramfs-linux.img\noptions {cmdline}\n",
        "::/loader/entries/arch.conf")


def is_ext(path):
    with open(path, "rb") as f:
        f.seek(1024 + 56)
        return f.read(2) == b"\x53\xef"


def e2fs(tool):
    return shutil.which(tool) or f"/opt/homebrew/opt/e2fsprogs/sbin/{tool}"


def prepare_root(src, size, tmp):
    """A copy of the ext4 root grown to `size` bytes, with the ESP in its fstab."""
    out = os.path.join(tmp, "root.img")
    with open(out, "wb") as f:
        copy_sparse(src, f, 0)
        f.truncate(max(size, os.path.getsize(src)))
    quiet = lambda *a, **kw: subprocess.run(a, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, **kw)
    # e2fsck exits 1 when it has repaired something, which is fine; resize2fs wants it to have run.
    if quiet(e2fs("e2fsck"), "-fy", out).returncode > 1:
        raise SystemExit(f"{src}: the filesystem is damaged")
    quiet(e2fs("resize2fs"), out, check=True)
    fstab = os.path.join(tmp, "fstab")
    with open(fstab, "w") as f:
        f.write(FSTAB)
    for cmd in ("rm /etc/fstab", f"write {fstab} /etc/fstab", "sif /etc/fstab mode 0100644",
                "sif /etc/fstab uid 0", "sif /etc/fstab gid 0"):
        quiet(e2fs("debugfs"), "-w", "-R", cmd, out, check=True)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default="artifacts/arch.img")
    ap.add_argument("--out", default="artifacts/arch-uefi.img")
    ap.add_argument("--kernel", default="artifacts/arch-Image")
    ap.add_argument("--initrd", default="artifacts/arch-initramfs.img")
    ap.add_argument("--tarball", default="artifacts/archlinuxarm.tar.gz", help="rootfs tarball to take systemd-boot from")
    ap.add_argument("--loader", default=None, help="boot loader .efi (default: systemd-boot from --tarball)")
    ap.add_argument("--size", type=int, default=500_107_862_016,
                    help="disk size in bytes; keep equal to the NVMe size in the hardware profile (default: 500 GB)")
    ap.add_argument("--root-size", type=int, default=64, help="grow the root filesystem to this many GiB (default: 64)")
    ap.add_argument("--force", action="store_true", help="replace an existing --out")
    ap.add_argument("--cmdline", default="root=/dev/nvme0n1p2 rw console=ttyAMA0")
    a = ap.parse_args()
    for p in (a.root, a.kernel, a.initrd, a.loader or a.tarball):
        if not os.path.exists(p):
            raise SystemExit(f"missing {p}")

    if os.path.exists(a.out) and not a.force:
        raise SystemExit(f"{a.out} exists; building it again would erase everything in the guest (--force to do that)")

    ext = is_ext(a.root)
    root_size = os.path.getsize(a.root)
    if ext:
        root_size = max(root_size, a.root_size << 30)
    root_sectors = root_size // SECTOR
    root_start = (ESP_START + ESP_SECTORS + ALIGN - 1) // ALIGN * ALIGN
    root_end = root_start + root_sectors - 1
    total = a.size // SECTOR  # the backup GPT lives in the last 33 sectors, like on a real disk
    if total < root_end + 1 + 33:
        raise SystemExit(f"--size too small: need at least {(root_end + 34) * SECTOR} bytes")
    disk_guid = uuid.uuid4()

    entries = bytearray(128 * 128)
    entries[0:128] = entry(ESP_TYPE, uuid.uuid4(), ESP_START, ESP_START + ESP_SECTORS - 1, "EFI System")
    entries[128:256] = entry(LINUX_TYPE, uuid.uuid4(), root_start, root_end, "root")
    ecrc = zlib.crc32(bytes(entries)) & 0xFFFFFFFF
    first_usable, last_usable = 34, total - 34

    mbr = bytearray(SECTOR)
    mbr[446:462] = struct.pack("<B3sB3sII", 0, b"\x00\x02\x00", 0xEE, b"\xff\xff\xff", 1, min(total - 1, 0xFFFFFFFF))
    mbr[510:512] = b"\x55\xaa"

    with tempfile.TemporaryDirectory() as td:
        esp = os.path.join(td, "esp.img")
        loader = a.loader
        if not loader:
            loader = os.path.join(td, "systemd-bootaa64.efi")
            member = "./usr/lib/systemd/boot/efi/systemd-bootaa64.efi"
            with open(loader, "wb") as f:
                subprocess.run(["tar", "-xzOf", a.tarball, member], check=True, stdout=f)
        build_esp(esp, loader, a.kernel, a.initrd, a.cmdline, td)
        root = prepare_root(a.root, root_size, td) if ext else a.root
        with open(a.out, "wb") as f:
            f.truncate(total * SECTOR)
            f.write(mbr)
            f.write(gpt_header(1, total - 1, first_usable, last_usable, disk_guid, 2, ecrc))
            f.write(entries)
            copy_sparse(esp, f, ESP_START * SECTOR)
            copy_sparse(root, f, root_start * SECTOR)
            f.seek((total - 33) * SECTOR)
            f.write(entries)
            f.write(gpt_header(total - 1, 1, first_usable, last_usable, disk_guid, total - 33, ecrc))
    print(f"{a.out}: {total * SECTOR >> 20} MiB (sparse), ESP p1 @ LBA {ESP_START}, root p2 @ LBA {root_start}")


if __name__ == "__main__":
    main()
