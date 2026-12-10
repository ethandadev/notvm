#!/usr/bin/env python3
"""Unit test for scripts/make-uefi-disk.py: GPT checksums, partitions and ESP contents. Runs no VM.

Needs `mtools`. Run: python3 tests/test_uefi_disk.py
"""
import os, struct, subprocess, sys, tempfile, unittest, zlib

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "scripts", "make-uefi-disk.py")
SECTOR = 512
SIZE = 700 * 1024 * 1024
E2FS = "/opt/homebrew/opt/e2fsprogs/sbin"


class UefiDisk(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        path = lambda n: os.path.join(cls.tmp.name, n)
        for name, data in (("kernel", b"MZ kernel"), ("initrd", b"initrd"), ("loader", b"MZ loader")):
            with open(path(name), "wb") as f:
                f.write(data)
        with open(path("root"), "wb") as f:
            f.write(b"ROOTFS-START")
            f.truncate(8 * 1024 * 1024)
        cls.disk = path("disk.img")
        cls.command = [sys.executable, SCRIPT, "--root", path("root"), "--kernel", path("kernel"), "--initrd",
                       path("initrd"), "--loader", path("loader"), "--out", cls.disk, "--size", str(SIZE)]
        subprocess.run(cls.command, check=True, stdout=subprocess.DEVNULL)

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def read(self, lba, count=1):
        with open(self.disk, "rb") as f:
            f.seek(lba * SECTOR)
            return f.read(count * SECTOR)

    def header(self, lba):
        h = self.read(lba)
        self.assertEqual(h[:8], b"EFI PART")
        self.assertEqual(zlib.crc32(h[:16] + bytes(4) + h[20:92]), struct.unpack_from("<I", h, 16)[0])
        my, alt = struct.unpack_from("<QQ", h, 24)
        entries_lba, count, size, crc = struct.unpack_from("<QIII", h, 72)
        entries = self.read(entries_lba, count * size // SECTOR)
        self.assertEqual(zlib.crc32(entries), crc)
        return my, alt, entries

    def test_an_existing_disk_is_not_overwritten(self):
        before = os.path.getmtime(self.disk)
        r = subprocess.run(self.command, capture_output=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(b"--force", r.stderr)
        self.assertEqual(os.path.getmtime(self.disk), before)

    @unittest.skipUnless(os.path.exists(f"{E2FS}/mke2fs"), "needs e2fsprogs")
    def test_ext4_root_is_grown_and_mounts_the_esp(self):
        path = lambda n: os.path.join(self.tmp.name, n)
        with open(path("ext4"), "wb") as f:
            f.truncate(64 * 1024 * 1024)
        subprocess.run([f"{E2FS}/mke2fs", "-q", "-t", "ext4", path("ext4")], check=True)
        subprocess.run([f"{E2FS}/debugfs", "-w", "-R", "mkdir etc", path("ext4")], check=True, capture_output=True)
        command = list(self.command)
        command[command.index("--root") + 1] = path("ext4")
        command[command.index("--out") + 1] = path("ext4-disk")
        command[command.index("--size") + 1] = str(2 << 30)
        subprocess.run(command + ["--root-size", "1"], check=True, stdout=subprocess.DEVNULL)
        with open(path("ext4-disk"), "rb") as f:
            f.seek(SECTOR * 2)
            first, last = struct.unpack_from("<QQ", f.read(256), 128 + 32)
            self.assertEqual((last - first + 1) * SECTOR, 1 << 30)
            f.seek(first * SECTOR + 1024)
            superblock = f.read(64)
        blocks, log_size = struct.unpack_from("<I", superblock, 4)[0], struct.unpack_from("<I", superblock, 24)[0]
        self.assertEqual(blocks * (1024 << log_size), 1 << 30)
        fs = f"{path('ext4-disk')}?offset={first * SECTOR}"
        fstab = subprocess.run([f"{E2FS}/debugfs", "-R", "cat /etc/fstab", fs], check=True, capture_output=True).stdout
        self.assertIn(b"/dev/nvme0n1p1 /boot vfat", fstab)

    def test_size_and_protective_mbr(self):
        self.assertEqual(os.path.getsize(self.disk), SIZE)
        mbr = self.read(0)
        self.assertEqual((mbr[450], mbr[510:512]), (0xEE, b"\x55\xaa"))

    def test_primary_and_backup_gpt_agree(self):
        last = SIZE // SECTOR - 1
        my, alt, primary = self.header(1)
        self.assertEqual((my, alt), (1, last))
        my, alt, backup = self.header(last)
        self.assertEqual((my, alt), (last, 1))
        self.assertEqual(primary, backup)

    def test_root_partition_holds_the_filesystem(self):
        entries = self.header(1)[2]
        first = struct.unpack_from("<Q", entries, 128 + 32)[0]
        self.assertEqual(first % 2048, 0)
        self.assertTrue(self.read(first).startswith(b"ROOTFS-START"))

    def test_esp_is_laid_out_for_systemd_boot(self):
        esp = f"{self.disk}@@{2048 * SECTOR}"
        cat = lambda p: subprocess.run(["mtype", "-i", esp, p], check=True, capture_output=True).stdout
        self.assertEqual(cat("::/EFI/BOOT/BOOTAA64.EFI"), b"MZ loader")
        self.assertIn(b"default arch.conf", cat("::/loader/loader.conf"))
        entry = cat("::/loader/entries/arch.conf")
        self.assertIn(b"linux /Image\n", entry)
        self.assertIn(b"root=/dev/nvme0n1p2", entry)


if __name__ == "__main__":
    unittest.main()
