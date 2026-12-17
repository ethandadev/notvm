# Makes the frames in this directory with the `zstd` program (version 1.6.0): python3 -I make-fixtures.py <this directory>.
# The generators `text` and `mixed` are the same as in tests.rs, which makes the data again to compare with.
import sys, subprocess
out = sys.argv[1]
M = (1<<64)-1
class Rng:
    def __init__(s, seed): s.x = ((seed * 0x9e3779b97f4a7c15) & M) | 1
    def next(s):
        x = s.x
        x ^= (x << 13) & M; x ^= x >> 7; x ^= (x << 17) & M
        s.x = x; return x
WORDS = [b"the", b"quick", b"disk", b"cluster", b"image", b"virtual", b"machine", b"zstd", b"block", b"of", b"and", b"qcow2", b"backing", b"file", b"sparse", b"literal", b"match", b"offset", b"table"]
def text(n):
    r = Rng(5); o = bytearray()
    while len(o) < n:
        o += WORDS[r.next() % len(WORDS)]; o += b" " if r.next() % 9 else b"\n"
    return bytes(o[:n])
def mixed(n):
    r = Rng(6); o = bytearray()
    while len(o) < n:
        k = r.next() % 4
        if k == 0: o += bytes((r.next() & 255) for _ in range(1 + r.next() % 200))
        elif k == 1: o += bytes([r.next() & 255]) * (1 + r.next() % 300)
        elif k == 2 and len(o) > 10:
            a = r.next() % len(o); o += o[a:a + 1 + r.next() % 100]
        else: o += text(1 + r.next() % 150)
    return bytes(o[:n])
def pattern(n):
    return bytes(((i * 7 + i // 300) % 251) for i in range(n))
def z(data, *args):
    return subprocess.run(["zstd", "-q", "-c", *args], input=data, capture_output=True, check=True).stdout
cases = {
 "text-l1": (text(20000), ["-1"]), "text-l3": (text(20000), ["-3"]), "text-l19": (text(20000), ["-19"]),
 "text-l3-nocheck": (text(20000), ["-3", "--no-check"]),
 "mixed-l3": (mixed(30000), ["-3"]), "mixed-l12-nocheck": (mixed(30000), ["-12", "--no-check"]),
 "zeros": (bytes(100000), ["-3"]), "tiny": (b"hello", ["-3"]),
 # Blocks of about a kilobyte, so that tables and Huffman trees are repeated from block to block.
 "text-small-blocks": (text(30000), ["--target-compressed-block-size=1024", "-3"]),
 "mixed-small-blocks": (mixed(30000), ["--target-compressed-block-size=1024", "-3"]),
 # A qcow2 cluster of 4 KiB, as qemu would make it (a level of 5, no checksum), for the images in ../tests.rs.
 "cluster-pattern": (pattern(4096), ["-5", "--no-check"]),
 "cluster-text": (text(4096), ["-5", "--no-check"]),
 # Runs of one byte: every sequence is alike, so its tables are one symbol (run-length mode).
 "runs": (b"".join(bytes([i % 7]) * 50 for i in range(300)), ["-3"]),
}
for name, (data, args) in cases.items():
    open(f"{out}/{name}.zst", "wb").write(z(data, *args))
    print(name, len(data), len(z(data, *args)))
