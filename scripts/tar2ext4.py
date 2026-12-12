#!/usr/bin/env python3
"""Populate an ext4 image from a tarball without root, preserving uid/gid/mode/symlinks/device nodes.

macOS's mke2fs can't read tarballs and we can't chown, so we drive debugfs with a generated script.
usage: tar2ext4.py <rootfs.tar[.gz]> <image.img>
"""
import os, shutil, subprocess, sys, tarfile, tempfile

tar_path, img = sys.argv[1], sys.argv[2]
DEBUGFS = shutil.which("debugfs") or "/opt/homebrew/opt/e2fsprogs/sbin/debugfs"
stage = tempfile.mkdtemp(prefix="tar2ext4-", dir=os.path.dirname(os.path.abspath(img)))
cmds, skipped, n = [], 0, 0
dirs, files, links, nodes = [], [], [], []
hard = {}

def norm(name):
    return "/" + name.lstrip("./").rstrip("/")


def unsafe(text):
    """debugfs reads one command a line, split at blanks and double quotes: a name or link target holding any of those could
    say more than was meant, and debugfs can read and write the Mac's files."""
    return any(c.isspace() or c == '"' or not c.isprintable() for c in text)

with tarfile.open(tar_path, "r|*") as tf:
    for m in tf:
        p = norm(m.name)
        if p == "/":
            continue
        if unsafe(p) or (m.issym() or m.islnk()) and unsafe(m.linkname):
            skipped += 1
            continue
        meta = (m.uid, m.gid, m.mode & 0o7777)
        if m.isdir():
            dirs.append((p, meta))
        elif m.isreg():
            n += 1
            dst = os.path.join(stage, str(n))
            with open(dst, "wb") as out:
                shutil.copyfileobj(tf.extractfile(m), out)
            files.append((dst, p, meta))
            hard[p] = dst
        elif m.issym():
            links.append((p, m.linkname, meta))
        elif m.islnk():
            links.append((p, "HARD:" + norm(m.linkname), meta))
        elif m.ischr() or m.isblk():
            nodes.append((p, "c" if m.ischr() else "b", m.devmajor, m.devminor, meta))
        else:
            skipped += 1

def mode_str(typebits, mode):
    return "0%o" % (typebits | mode)


def setmeta(p, typebits, meta):
    uid, gid, mode = meta
    return [f"sif {p} mode {mode_str(typebits, mode)}", f"sif {p} uid {uid}", f"sif {p} gid {gid}"]


dirs.sort(key=lambda d: d[0].count("/"))
for p, meta in dirs:
    cmds.append(f"mkdir {p}")
    cmds += setmeta(p, 0o040000, meta)
for src, p, meta in files:
    cmds.append(f"write {src} {p}")
    cmds += setmeta(p, 0o100000, meta)
for p, target, meta in links:
    if target.startswith("HARD:"):
        # debugfs's `ln` can't grow a full directory, so materialise hard links as copies.
        src = hard.get(target[5:])
        if src:
            cmds.append(f"write {src} {p}")
            cmds += setmeta(p, 0o100000, meta)
        else:
            skipped += 1
    else:
        cmds.append(f"symlink {p} {target}")
        cmds += [f"sif {p} uid {meta[0]}", f"sif {p} gid {meta[1]}"]
for p, kind, maj, mi, meta in nodes:
    cmds.append(f"mknod {p} {kind} {maj} {mi}")
    cmds.append(f"sif {p} mode {mode_str(0o020000 if kind == 'c' else 0o060000, meta[2])}")
    cmds += [f"sif {p} uid {meta[0]}", f"sif {p} gid {meta[1]}"]

script = os.path.join(stage, "script.dbg")
open(script, "w").write("\n".join(cmds) + "\n")
print(f"{len(dirs)} dirs, {len(files)} files, {len(links)} links, {len(nodes)} nodes, {skipped} skipped", file=sys.stderr)
r = subprocess.run([DEBUGFS, "-w", "-f", script, img], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
errs = [l for l in r.stderr.splitlines() if l and not l.startswith("debugfs")]
print(f"debugfs finished, {len(errs)} messages", file=sys.stderr)
for l in errs[:10]:
    print("  ", l, file=sys.stderr)
shutil.rmtree(stage)
