#!/bin/sh
# Fetch Microsoft's Secure Boot certificates and revocation list (github.com/microsoft/secureboot_objects) and
# turn them into the signature lists scripts/build-firmware.sh builds into the firmware: the same keys a PC sold
# with Windows has. Output: artifacts/secureboot/.
set -e
cd "$(dirname "$0")/.."
mkdir -p artifacts/secureboot
cd artifacts/secureboot
BASE=https://raw.githubusercontent.com/microsoft/secureboot_objects/main
get() { [ -s "$1" ] || { curl -sSfL -o "$1.part" "$BASE/$2" && mv "$1.part" "$1"; }; }
get pk.der PreSignedObjects/PK/Certificate/WindowsOEMDevicesPK.der
get kek-2011.der PreSignedObjects/KEK/Certificates/MicCorKEKCA2011_2011-06-24.der
get kek-2023.der "PreSignedObjects/KEK/Certificates/microsoft%20corporation%20kek%202k%20ca%202023.der"
get db-windows-2011.der PreSignedObjects/DB/Certificates/MicWinProPCA2011_2011-10-19.der
get db-windows-2023.der "PreSignedObjects/DB/Certificates/windows%20uefi%20ca%202023.der"
get db-uefi-2011.der PreSignedObjects/DB/Certificates/MicCorUEFCA2011_2011-06-27.der
get db-uefi-2023.der "PreSignedObjects/DB/Certificates/microsoft%20uefi%20ca%202023.der"
get dbx-update.bin PostSignedObjects/DBX/arm64/DBXUpdate.bin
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
