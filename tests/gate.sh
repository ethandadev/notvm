#!/bin/bash
# May this build be released? Every step says ok, or FAIL and the end of the log that shows why. Each runs on a fresh
# APFS clone of the lab machine (scripts/lab-vm.sh create), headless, and only what this script started is stopped.
#
#   tests/gate.sh --app <notvm.app> --from <last release's notvm.app> [--3d]
#   tests/gate.sh --quick [--notvm <binary>]        boot Linux from Alpine's kernel: needs no lab machine
#
#   --app <notvm.app>   the build to judge (default build/notvm.app)
#   --from <notvm.app>  the last release: it makes the machine that the build is then given. --no-update leaves it out
#   --3d                also 3D in the guest's desktop
#   --only <step,...>   some steps: boot reboot suspend snapshot sandbox second_disk 3d update update_v09
#   --keep              keep the machine's folder
#
# GATE_LAB (~/notvm-lab) holds pristine.img and key; GATE_SSH_PORT (2500) is the port forwarded to the guest;
# GATE_CPUS (4) is how many processors the machine has.
# It ends with 0 only if every step that ran said ok.
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SOURCE=${GATE_LAB:-$HOME/notvm-lab}
PORT=${GATE_SSH_PORT:-2500}
APP=$ROOT/build/notvm.app
FROM=
BINARY=
QUICK= THREE_D= NO_UPDATE= KEEP= ONLY=

die() { echo "gate: $*" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case $1 in
    --quick) QUICK=1 ;;
    --notvm) [ $# -ge 2 ] || die "--notvm needs a binary"; BINARY=$2; shift ;;
    --app) [ $# -ge 2 ] || die "--app needs a notvm.app"; APP=$2; shift ;;
    --from) [ $# -ge 2 ] || die "--from needs a notvm.app"; FROM=$2; shift ;;
    --no-update) NO_UPDATE=1 ;;
    --3d) THREE_D=1 ;;
    --only) [ $# -ge 2 ] || die "--only needs step names"; ONLY=,$2,; shift ;;
    --keep) KEEP=1 ;;
    -h | --help) sed -n '2,16p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option $1 (--help)" ;;
  esac
  shift
done

STEPS="boot reboot suspend snapshot sandbox second_disk 3d update update_v09"
only() { [[ $ONLY == *,$1,* ]]; }
if [ -n "$ONLY" ]; then
  for step in $(echo "$ONLY" | tr ',' ' '); do
    [[ " $STEPS " == *" $step "* ]] || die "no step '$step' (the steps: $STEPS)"
  done
  if only 3d; then THREE_D=1; fi
  if [ -z "$FROM" ] && { only update || only update_v09; }; then die "the update steps need --from <notvm.app>"; fi
fi

if [ -n "$QUICK" ]; then
  NOTVM=${BINARY:-$ROOT/target/release/notvm}
  [ -x "$NOTVM" ] || die "no notvm at $NOTVM (./build.sh makes one)"
  if NOTVM=$NOTVM "$ROOT/tests/boot_linux.sh"; then echo "ok   quick: boot"; exit 0; fi
  echo "FAIL quick: boot"
  exit 1
fi

# absolute APP: the two paths inside it that lab-vm.sh is given
binary_of() { echo "$(cd "$1" && pwd)/Contents/Helpers/notvm"; }
firmware_of() { echo "$(cd "$1" && pwd)/Contents/Resources/notvm-efi.fd"; }
for app in "$APP" ${FROM:+"$FROM"}; do
  [ -x "$app/Contents/Helpers/notvm" ] && [ -f "$app/Contents/Resources/notvm-efi.fd" ] || die "$app is not a built notvm.app"
done
for file in pristine.img key; do [ -f "$SOURCE/$file" ] || die "no $SOURCE/$file (scripts/lab-vm.sh create makes it)"; done

WORK=$(mktemp -d "${TMPDIR:-/tmp}/notvm-gate.XXXXXX") || die "no work folder"
WORK=$(cd "$WORK" && pwd -P)
M=$WORK/m
LOGS=$WORK/logs
DISK=$M/lab.img
mkdir -p "$M" "$LOGS"

export NOTVM_LAB=$M LAB_SSH_PORT=$PORT LAB_CPUS=${GATE_CPUS:-4} LAB_MEM=4096
export NOTVM_BIN NOTVM_FIRMWARE
# lab-vm.sh leaves the machine to itself, so it is given this in the binary's place, which notes how a machine ended.
# The .app/ in its path keeps lab-vm.sh from choosing a 3D library for it.
SHIM=$M/gate.app/notvm
STATUS=$M/status
mkdir -p "$M/gate.app"
cat >"$SHIM" <<'EOS'
#!/bin/bash
[ "$1" = --firmware ] || exec "$GATE_REAL" "$@"
"$GATE_REAL" "$@"
status=$?
echo "$status" >"$GATE_STATUS"
exit "$status"
EOS
chmod +x "$SHIM"
export GATE_REAL GATE_STATUS=$STATUS
# which build runs the machine
use() { GATE_REAL=$(binary_of "$1"); NOTVM_BIN=$SHIM; NOTVM_FIRMWARE=$(firmware_of "$1"); }
use "$APP"

lab() { "$ROOT/scripts/lab-vm.sh" "$@"; }
# The processes that have this run's disk open: nobody else's, the folder being new.
ours() { pgrep -f "$DISK" || true; }

cleanup() {
  trap - EXIT INT TERM
  [ -f "$M/lab.pid" ] && lab stop >/dev/null 2>&1
  local pid
  for pid in $(ours); do kill "$pid" 2>/dev/null; done
  if [ -n "$KEEP" ]; then
    echo "kept: $WORK"
  elif [ "${FAILED:-1}" = 0 ]; then
    rm -rf "$WORK"
  else
    rm -rf "$M"
    echo "logs: $LOGS"
  fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

free=$(df -m "$WORK" | awk 'NR == 2 { print $4 }')
[ "$free" -ge 20000 ] || die "only $free MB free; 20000 are needed"
cp -c "$SOURCE/pristine.img" "$M/pristine.img" || die "cannot clone the lab machine (APFS, same volume as \$TMPDIR)"
for kind in nvram tpm; do
  [ -f "$SOURCE/pristine.img.$kind" ] && cp -c "$SOURCE/pristine.img.$kind" "$M/pristine.img.$kind"
done
cp "$SOURCE/key" "$M/key" && chmod 600 "$M/key"
printf 'disk_bytes = %s\n' "$(stat -f %z "$M/pristine.img")" >"$M/lab.profile"

# ---- what the steps are made of ----------------------------------------------------------------------------------

guest() { lab ssh "$@"; }
fresh() { rm -rf "$DISK.snapshots"; lab reset; }
start() {
  rm -f "$STATUS"
  lab start "$@" || { tail -30 "$M/lab.log"; return 1; }
}
wait_gone() { # seconds
  local end=$((SECONDS + $1))
  while [ -n "$(ours)" ]; do
    [ $SECONDS -lt "$end" ] || { echo "notvm is still running after $1 s"; tail -20 "$M/lab.log"; return 1; }
    sleep 1
  done
  local status
  status=$(cat "$STATUS" 2>/dev/null || echo unknown)
  [ "$status" = 0 ] || { echo "notvm ended with status $status"; tail -20 "$M/lab.log"; return 1; }
}
# The guest powers itself off, and the process ends by itself: no kill.
# On a busy Mac an ssh connection can be lost, so the guest is asked again until it goes.
power_off() {
  local end=$((SECONDS + 90)) again=0
  while [ -n "$(ours)" ] && [ $SECONDS -lt "$end" ]; do
    if [ $SECONDS -ge $again ]; then
      guest 'sync; sudo systemctl poweroff' || true
      again=$((SECONDS + 10))
    fi
    sleep 1
  done
  wait_gone 0
}
boot_id() { guest cat /proc/sys/kernel/random/boot_id; }
same() { # what, expected, got
  [ "$2" = "$3" ] || { echo "$1: expected '$2', got '$3'"; return 1; }
}
reboot_guest() {
  local before end now again=0
  before=$(boot_id)
  end=$((SECONDS + 180))
  while [ $SECONDS -lt "$end" ]; do
    # Asked again, should the request have been lost, for as long as the first boot answers.
    if now=$(boot_id 2>/dev/null) && [ -n "$now" ]; then
      [ "$now" = "$before" ] || return 0
      if [ $SECONDS -ge $again ]; then
        guest 'sync; sudo systemctl reboot' || true
        again=$((SECONDS + 15))
      fi
    fi
    sleep 2
  done
  echo "no second boot within 180 s"
  tail -30 "$M/lab.log"
  return 1
}
suspend_and_resume() {
  local before pid
  before=$(boot_id)
  pid=$(guest 'nohup sleep 1000 >/dev/null 2>&1 & echo $!')
  "$NOTVM_BIN" ctl "$DISK" suspend
  wait_gone 120
  [ -f "$DISK.suspend" ] || { echo "no $DISK.suspend"; return 1; }
  start "$@"
  same "boot id after resuming" "$before" "$(boot_id)"
  guest "kill -0 $pid"
  [ ! -f "$DISK.suspend" ] || { echo "the saved state was not used up"; return 1; }
}

# ---- the steps ---------------------------------------------------------------------------------------------------

step_boot() {
  fresh
  start
  same processors "$LAB_CPUS" "$(guest nproc)"
  guest 'ip route | grep -q ^default'
  local state
  state=$(guest 'systemctl is-system-running --wait' || true)
  [ "$state" = running ] || { echo "systemd says $state"; guest 'systemctl --failed --no-legend' || true; return 1; }
  power_off
}

step_reboot() {
  fresh
  start
  guest 'echo kept >gate; sync'
  reboot_guest
  same "the file after a reboot" kept "$(guest cat gate)"
  power_off
}

step_suspend() {
  fresh
  start
  suspend_and_resume
  power_off
}

step_snapshot() {
  fresh
  start
  guest 'echo before >gate'
  power_off
  "$NOTVM_BIN" snapshot "$DISK" save gate
  start
  guest 'echo after >gate'
  power_off
  "$NOTVM_BIN" snapshot "$DISK" restore gate
  start
  same "the file after restoring" before "$(guest cat gate)"
  power_off
}

# A machine that did not take the sandbox says so and runs all the same: that is a failure here.
step_sandbox() {
  fresh
  start --opt --sandbox
  if grep -a "not sandboxed" "$M/lab.log"; then return 1; fi
  guest 'echo kept >gate; sync'
  reboot_guest
  same "the file after a reboot" kept "$(guest cat gate)"
  suspend_and_resume --opt --sandbox
  if grep -a "not sandboxed" "$M/lab.log"; then return 1; fi
  power_off
}

disk_of_1gib() { guest "lsblk -bdno NAME,SIZE | awk '\$2 == 1073741824 { print \$1 }'"; }

step_second_disk() {
  fresh
  rm -f "$M/second.img"
  truncate -s 1g "$M/second.img"
  start --opt --second-disk --opt "$M/second.img"
  local name
  name=$(disk_of_1gib)
  [ -n "$name" ] || { echo "the guest has no 1 GiB disk"; guest lsblk; return 1; }
  guest "printf second-disk | sudo dd of=/dev/$name conv=fsync status=none"
  power_off
  same "what the guest wrote, in the file" second-disk "$(head -c 11 "$M/second.img")"
  start --opt --second-disk --opt "$M/second.img"
  # Linux may name the disks in another order on another start.
  same "what the guest reads back" second-disk "$(guest "sudo head -c 11 /dev/$(disk_of_1gib)")"
  power_off
}

step_3d() {
  fresh
  start --3d
  local out end=$((SECONDS + 90))
  until out=$(guest 'DISPLAY=:0 glxinfo -B' 2>&1); do
    [ $SECONDS -lt "$end" ] || { echo "$out"; return 1; }
    sleep 3
  done
  echo "$out"
  echo "$out" | grep -i "renderer string" | grep -qi virgl || { echo "not drawn by virgl"; return 1; }
  guest 'DISPLAY=:0 timeout 120 glmark2 -b build:duration=3 -s 640x480'
  power_off
}

# What a guest ties itself to. An update must show an existing machine the same.
hardware() {
  guest 'lspci -nn
    sudo lspci -vv | grep -E "^[0-9a-f]|Capabilities"
    for f in sys_vendor product_name product_version product_serial product_uuid bios_version board_name; do
      echo "$f: $(sudo cat /sys/class/dmi/id/$f 2>/dev/null)"
    done
    lsblk -dno NAME,SIZE,MODEL,SERIAL
    lsusb | sed "s/^Bus [0-9]* Device [0-9]*: //" | sort
    cat /sys/class/net/e*/address
    nproc'
}

# The old release's machine, then the same machine under the build: with the identity file $1 says, if it says one.
update() {
  use "$FROM"
  echo "from $("$NOTVM_BIN" --version)"
  fresh
  [ -z "${1:-}" ] || printf '%s\n' "$1" >"$DISK.identity"
  start
  guest 'echo from-the-old-release >gate; sync'
  hardware >"$LOGS/hardware.before"
  power_off
  [ ! -f "$DISK.identity" ] || cp "$DISK.identity" "$LOGS/identity.before"
  "$NOTVM_BIN" snapshot "$DISK" save old
  start
  local before
  before=$(boot_id)
  "$NOTVM_BIN" ctl "$DISK" suspend
  wait_gone 120

  use "$APP"
  echo "to $("$NOTVM_BIN" --version)"
  start
  same "the old release's suspended machine, resumed" "$before" "$(boot_id)"
  power_off
  start
  same "the old release's file" from-the-old-release "$(guest cat gate)"
  hardware >"$LOGS/hardware.after"
  diff "$LOGS/hardware.before" "$LOGS/hardware.after" || { echo "the machine's hardware changed"; return 1; }
  [ -z "${1:-}" ] || cmp "$LOGS/identity.before" "$DISK.identity"
  guest 'echo changed >gate'
  power_off
  "$NOTVM_BIN" snapshot "$DISK" restore old
  start
  same "the old release's snapshot, restored" from-the-old-release "$(guest cat gate)"
  power_off
}

# A machine as 1.0.0 makes them, on hardware revision 2, and one from before revisions, with no identity file.
step_update() { update "$(printf '6e6f74766d676174\ndefault\nhardware 2')"; }
step_update_v09() { update; }

# ---- run them ----------------------------------------------------------------------------------------------------

FAILED=0
RAN=0
run() { # step
  [ -z "$ONLY" ] || only "$1" || return 0
  RAN=$((RAN + 1))
  local began=$SECONDS status
  # Not in `if` or `||`, where bash would leave `set -e` out.
  (
    set -eE
    trap 'echo "failed at line $LINENO: $BASH_COMMAND"' ERR
    "step_$1"
  ) >"$LOGS/$1.log" 2>&1
  status=$?
  if [ $status = 0 ]; then
    echo "ok   $1 ($((SECONDS - began)) s)"
  else
    echo "FAIL $1 ($((SECONDS - began)) s)"
    tail -30 "$LOGS/$1.log" | sed 's/^/     /'
    FAILED=1
    # The next step starts from nothing.
    [ -f "$M/lab.pid" ] && lab stop >/dev/null 2>&1
    local pid
    for pid in $(ours); do kill "$pid" 2>/dev/null; done
  fi
}

echo "gate: $("$(binary_of "$APP")" --version), $APP"
for step in boot reboot suspend snapshot sandbox second_disk; do run "$step"; done
[ -z "$THREE_D" ] || run 3d
if [ -n "$FROM" ]; then
  run update
  run update_v09
elif [ -z "$NO_UPDATE" ] && [ -z "$ONLY" ]; then
  echo "FAIL update: no --from <last release's notvm.app> (--no-update leaves it out)"
  FAILED=1
fi
if [ $RAN = 0 ]; then echo "gate: no step ran"; FAILED=1; fi
if [ $FAILED = 0 ]; then echo "gate: every step that ran is ok"; else echo "gate: do not release"; fi
exit $FAILED
