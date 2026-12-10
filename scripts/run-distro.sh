#!/bin/sh
# Boot Debian or Ubuntu (make the disk first with scripts/fetch-distro.py). Quit: Ctrl-A x
#   ./scripts/run-distro.sh debian    first boot asks for a timezone and a root password
#   ./scripts/run-distro.sh ubuntu    log in as root / root; change it with passwd
# Options for notvm may follow the name, as may NOTVM_ARGS, CPUS and MEM (see run-uefi.sh).
cd "$(dirname "$0")/.."
NAME=${1:?usage: run-distro.sh debian|ubuntu}
shift
[ -f "artifacts/$NAME.img" ] || { echo "no artifacts/$NAME.img: run ./scripts/fetch-distro.py $NAME" >&2; exit 1; }
if [ "$NAME" != ubuntu ]; then
  exec ./scripts/run-uefi.sh --disk "artifacts/$NAME.img" "$@"
fi

# Ubuntu's image has no password: it asks cloud-init for settings, at the address in the hardware serial number.
# The guest reaches this Mac's loopback as 10.0.2.2.
SEED=$(mktemp -d)
printf '#cloud-config\ndisable_root: false\nchpasswd:\n  expire: false\n  users:\n    - {name: root, password: root, type: text}\n' >"$SEED/user-data"
printf 'instance-id: notvm-ubuntu\nlocal-hostname: ubuntu\n' >"$SEED/meta-data"
printf 'serial_number = ds=nocloud;s=http://10.0.2.2:8123/\n' >"$SEED/profile"
python3 -m http.server 8123 --bind 127.0.0.1 --directory "$SEED" >/dev/null 2>&1 &
SERVER=$!
trap 'kill $SERVER; rm -rf "$SEED"' EXIT
./scripts/run-uefi.sh --disk "artifacts/$NAME.img" --profile "$SEED/profile" "$@"
