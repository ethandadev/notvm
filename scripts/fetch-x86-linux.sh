#!/bin/sh
# Fetch a small x86-64 Linux from Alpine for the tests of notvm-pc: DIRECTORY/vmlinuz (the bzImage of
# linux-virt) and DIRECTORY/initramfs (Alpine's minirootfs with a small /init of ours). About 50 MB over one
# connection, checked through Alpine's own chain; nothing from the download is run here.
#
# Usage: scripts/fetch-x86-linux.sh DIRECTORY
set -eu

[ $# -eq 1 ] || { echo "usage: $0 DIRECTORY" >&2; exit 2; }
mkdir -p "$1"
out=$(cd "$1" && pwd)

if [ -f "$out/vmlinuz" ] && [ -f "$out/initramfs" ]; then
    echo "$out has a kernel and an initramfs already"
    exit 0
fi

exec python3 -I - "$out" <<'PYTHON'
import base64, gzip, hashlib, http.client, io, os, re, subprocess, sys, tarfile, tempfile, urllib.request, zlib

MIRROR = "https://dl-cdn.alpinelinux.org/alpine/latest-stable"
LIMIT = 100 * 1000 * 1000
out = sys.argv[1]
fetched = 0


def stop(why):
    sys.exit("fetch-x86-linux: " + why)


def fetch(path, keep=True):
    """A file of the mirror, kept in DIRECTORY/download so that it is never fetched twice."""
    global fetched
    name = path.rsplit("/", 1)[1]
    store = os.path.join(out, "download", name)
    if keep and os.path.exists(store):
        with open(store, "rb") as f:
            return f.read()
    print("fetching", name, flush=True)
    try:
        with urllib.request.urlopen(MIRROR + "/" + path, timeout=60) as answer:
            data = answer.read(LIMIT + 1 - fetched)
            length = answer.headers.get("Content-Length")
    except (OSError, http.client.HTTPException) as error:
        stop(f"{name} could not be fetched: {error}")
    fetched += len(data)
    if fetched > LIMIT:
        stop("more than 100 MB would be fetched; something is wrong")
    if length is not None and len(data) != int(length):
        stop(f"{name} came cut off: {len(data)} of {length} bytes")
    if keep:
        os.makedirs(os.path.dirname(store), exist_ok=True)
        with open(store + ".part", "wb") as f:
            f.write(data)
        os.rename(store + ".part", store)
    return data


def refuse(path, why):
    """A kept file that fails its check goes, so that the next run fetches it again."""
    store = os.path.join(out, "download", os.path.basename(path))
    if os.path.exists(store):
        os.remove(store)
    stop(why)


def streams(data, kept=None):
    """The gzip streams an .apk or an APKINDEX is made of, as they are."""
    parts = []
    while data:
        unpack = zlib.decompressobj(31)
        try:
            unpack.decompress(data)
        except zlib.error:
            pass  # not gzip at all: it has no end either
        if not unpack.eof:
            why = "a download is cut off or is not gzip"
            refuse(kept, why) if kept else stop(why)
        parts.append(data[: len(data) - len(unpack.unused_data)])
        data = unpack.unused_data
    return parts


def members(stream):
    return tarfile.open(fileobj=io.BytesIO(gzip.decompress(stream)), mode="r:")


def whole(data):
    return tarfile.open(fileobj=io.BytesIO(data), mode="r:gz")


# The root, against the published SHA-256.
releases = fetch("releases/x86_64/latest-releases.yaml", keep=False).decode()
entry = next((e for e in re.split(r"(?m)^-\s*$", releases) if "flavor: alpine-minirootfs\n" in e), None)
if entry is None:
    stop("latest-releases.yaml lists no minirootfs")
root_name = re.search(r"(?m)^\s*file: (alpine-minirootfs-[\w.]+-x86_64\.tar\.gz)\s*$", entry)
root_sum = re.search(r"(?m)^\s*sha256: ([0-9a-f]{64})\s*$", entry)
if not root_name or not root_sum:
    stop("latest-releases.yaml names no file or no sha256 for the minirootfs")
root = fetch("releases/x86_64/" + root_name[1])
if hashlib.sha256(root).hexdigest() != root_sum[1]:
    refuse(root_name[1], root_name[1] + " does not have the published sha256")

keys = {}
with whole(root) as tar:
    for member in tar:
        name = member.name.removeprefix("./")
        if name.startswith("etc/apk/keys/") and member.isfile():
            keys[name.rsplit("/", 1)[1]] = tar.extractfile(member).read()

# The index, against its signature with a key of that root.
index = fetch("main/x86_64/APKINDEX.tar.gz", keep=False)
parts = streams(index)
if len(parts) != 2:
    stop("APKINDEX.tar.gz is not a signature and an index")
with members(parts[0]) as tar:
    signature = tar.next()
    found = signature and re.fullmatch(r"\.SIGN\.(RSA|RSA256)\.(.+)", signature.name)
    if not found or found[2] not in keys:
        stop("APKINDEX.tar.gz is not signed with a key of the minirootfs")
    signed = tar.extractfile(signature).read()
with tempfile.TemporaryDirectory() as temp:
    for name, data in (("key", keys[found[2]]), ("signature", signed), ("index", parts[1])):
        with open(os.path.join(temp, name), "wb") as f:
            f.write(data)
    digest = "-sha1" if found[1] == "RSA" else "-sha256"
    check = subprocess.run(
        ["openssl", "dgst", digest, "-verify", temp + "/key", "-signature", temp + "/signature", temp + "/index"],
        capture_output=True,
    )
    if check.returncode != 0:
        stop("the signature of APKINDEX.tar.gz does not fit")
with members(parts[1]) as tar:
    listing = tar.extractfile("APKINDEX").read().decode()

# The package, against its checksum in the index and the data hash in its .PKGINFO.
package = None
for block in listing.split("\n\n"):
    fields = dict(line.split(":", 1) for line in block.splitlines() if ":" in line)
    if fields.get("P") == "linux-virt":
        package = fields
if package is None or not re.fullmatch(r"[\w.]+-r\d+", package.get("V", "")):
    stop("the index lists no linux-virt")
apk_name = "linux-virt-" + package["V"] + ".apk"
apk = fetch("main/x86_64/" + apk_name)
parts = streams(apk, apk_name)
if len(parts) != 3:
    refuse(apk_name, apk_name + " is not a signature, a control part and data")
if package.get("C") != "Q1" + base64.b64encode(hashlib.sha1(parts[1]).digest()).decode():
    refuse(apk_name, apk_name + " does not have the checksum the index gives")
with members(parts[1]) as tar:
    info = tar.extractfile(".PKGINFO").read().decode()
data_hash = re.search(r"(?m)^datahash = ([0-9a-f]{64})$", info)
if not data_hash or hashlib.sha256(parts[2]).hexdigest() != data_hash[1]:
    refuse(apk_name, "the data of " + apk_name + " does not have the hash .PKGINFO gives")
kernel = None
with members(parts[2]) as tar:
    for member in tar:
        if member.name == "boot/vmlinuz-virt" and member.isfile():
            kernel = tar.extractfile(member).read()
if kernel is None:
    stop(apk_name + " holds no boot/vmlinuz-virt")

# The initramfs: the root as it is in the archive, root without a password, and our /init.
INIT = b"""#!/bin/sh
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev 2>/dev/null
echo notvm > /proc/sys/kernel/hostname
while true; do
    setsid getty -L 115200 ttyS0 vt100
done
"""

archive = bytearray()
inode = 0


def entry_of(name, mode, data=b"", device=(0, 0)):
    """One record of cpio's newc format, everything owned by root."""
    global inode
    inode += 1
    encoded = name.encode() + b"\0"
    fields = (inode, mode, 0, 0, 1, 0, len(data), 0, 0, device[0], device[1], len(encoded), 0)
    archive.extend(b"070701" + b"".join(b"%08X" % f for f in fields) + encoded)
    archive.extend(b"\0" * (-len(archive) % 4))
    archive.extend(data)
    archive.extend(b"\0" * (-len(archive) % 4))


with whole(root) as tar:
    contents = {}
    for member in tar:
        name = member.name.removeprefix("./").strip("/")
        if name in ("", "."):
            continue
        mode = member.mode & 0o7777
        if member.isdir():
            entry_of(name, 0o040000 | mode)
        elif member.issym():
            entry_of(name, 0o120000 | 0o777, member.linkname.encode())
        elif member.isfile() or member.islnk():
            if member.islnk():
                data = contents[member.linkname.removeprefix("./")]
            else:
                data = contents[name] = tar.extractfile(member).read()
            if name == "etc/shadow":
                data = re.sub(rb"(?m)^root:[^:]*:", b"root::", data)
            elif name == "etc/securetty" and b"ttyS0\n" not in data:
                data += b"ttyS0\n"
            entry_of(name, 0o100000 | mode, data)
entry_of("dev/console", 0o020600, device=(5, 1))
entry_of("init", 0o100755, INIT)
entry_of("TRAILER!!!", 0)


def write(name, data):
    with open(os.path.join(out, name + ".part"), "wb") as f:
        f.write(data)
    os.rename(os.path.join(out, name + ".part"), os.path.join(out, name))


write("vmlinuz", kernel)
write("initramfs", gzip.compress(bytes(archive), mtime=0))
write("version", (apk_name + "\n" + root_name[1] + "\n").encode())
# Nothing else is wanted: the rest of the package and the other downloads go.
for name in (apk_name, root_name[1]):
    os.remove(os.path.join(out, "download", name))
os.rmdir(os.path.join(out, "download"))
print("wrote", out + "/vmlinuz", "and", out + "/initramfs", "from", apk_name, "and", root_name[1])
PYTHON
