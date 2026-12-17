#!/bin/sh
# Fetch Microsoft's Secure Boot certificates and revocation list (github.com/microsoft/secureboot_objects, at a pinned
# commit, each file checked against its sha256) and
# turn them into the signature lists scripts/build-firmware.sh builds into the firmware: the same keys a PC sold
# with Windows has. Output: artifacts/secureboot/.
set -e
cd "$(dirname "$0")/.."
mkdir -p artifacts/secureboot
cd artifacts/secureboot
# Pinned: a file of the repository's `main` today is not the one reviewed. To move to a newer commit, read what changed
# there, put its hash in COMMIT and the new sha256 of each file below (they are printed when one does not match).
COMMIT=81b51ff1a4bcbba9f61464df6c2d9413b86f687d
BASE=https://raw.githubusercontent.com/microsoft/secureboot_objects/$COMMIT
sha256_of() { shasum -a 256 "$1" | awk '{ print $1 }'; }
# get <file> <path in the repository> <sha256 it must have>
get() {
  if [ -s "$1" ] && [ "$(sha256_of "$1")" = "$3" ]; then return; fi
  rm -f "$1"
  curl -sSfL -o "$1.part" "$BASE/$2"
  have=$(sha256_of "$1.part")
  if [ "$have" != "$3" ]; then
    rm -f "$1.part"
    echo "$1: sha256 $have is not the $3 expected of $COMMIT" >&2
    exit 1
  fi
  mv "$1.part" "$1"
}
get pk.der PreSignedObjects/PK/Certificate/WindowsOEMDevicesPK.der 2f569e8edaf9657dc4951c29598725255c7f821472db71374211fe44d082546f
get kek-2011.der PreSignedObjects/KEK/Certificates/MicCorKEKCA2011_2011-06-24.der a1117f516a32cefcba3f2d1ace10a87972fd6bbe8fe0d0b996e09e65d802a503
get kek-2023.der "PreSignedObjects/KEK/Certificates/microsoft%20corporation%20kek%202k%20ca%202023.der" 3cd3f0309edae228767a976dd40d9f4affc4fbd5218f2e8cc3c9dd97e8ac6f9d
get db-windows-2011.der PreSignedObjects/DB/Certificates/MicWinProPCA2011_2011-10-19.der e8e95f0733a55e8bad7be0a1413ee23c51fcea64b3c8fa6a786935fddcc71961
get db-windows-2023.der "PreSignedObjects/DB/Certificates/windows%20uefi%20ca%202023.der" 076f1fea90ac29155ebf77c17682f75f1fdd1be196da302dc8461e350a9ae330
get db-uefi-2011.der PreSignedObjects/DB/Certificates/MicCorUEFCA2011_2011-06-27.der 48e99b991f57fc52f76149599bff0a58c47154229b9f8d603ac40d3500248507
get db-uefi-2023.der "PreSignedObjects/DB/Certificates/microsoft%20uefi%20ca%202023.der" f6124e34125bee3fe6d79a574eaa7b91c0e7bd9d929c1a321178efd611dad901
get dbx-update.bin PostSignedObjects/DBX/arm64/DBXUpdate.bin ec68522271e9ac6c936c8731ce0d74417f8ed39296e85ab0e5801af195459214
python3 -I - <<'PY'
import struct, uuid

X509 = uuid.UUID("a5c059a1-94e4-4aa7-87b5-ab155c2bf072").bytes_le
MICROSOFT = uuid.UUID("77fa9abd-0359-4d32-bd60-28f4e78f784b").bytes_le

def lists(*names):
    out = b""
    for name in names:
        der = open(name, "rb").read()
        size = 16 + len(der)
        out += X509 + struct.pack("<III", 28 + size, 0, size) + MICROSOFT + der
    return out

def write(name, data):
    open(name, "wb").write(data)

write("pk.esl", lists("pk.der"))
write("kek.esl", lists("kek-2011.der", "kek-2023.der"))
write("db.esl", lists("db-windows-2011.der", "db-windows-2023.der", "db-uefi-2011.der", "db-uefi-2023.der"))
# The revocation list comes as a signed update: a time, a signature of the length it states, then the list.
update = open("dbx-update.bin", "rb").read()
write("dbx.esl", update[16 + struct.unpack_from("<I", update, 16)[0]:])
PY
echo "keys: artifacts/secureboot"
