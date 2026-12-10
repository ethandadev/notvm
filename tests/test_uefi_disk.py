#!/usr/bin/env python3
"""Unit test for scripts/make-uefi-disk.py: GPT checksums, partitions and ESP contents. Runs no VM.

Needs `mtools`. Run: python3 tests/test_uefi_disk.py
"""
import os, struct, subprocess, sys, tempfile, unittest, zlib

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "scripts", "make-uefi-disk.py")
SECTOR = 512
SIZE = 400 * 1024 * 1024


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
        subprocess.run(
            [sys.executable, SCRIPT, "--root", path("root"), "--kernel", path("kernel"), "--initrd", path("initrd"),
             "--loader", path("loader"), "--out", cls.disk, "--size", str(SIZE)],
            check=True, stdout=subprocess.DEVNULL,
        )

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
