#!/bin/bash
# A throwaway Debian 13 (arm64) test machine that a script or an agent controls completely: known login, ssh,
# passwordless sudo, a desktop and the graphics test tools. Everything lives outside the checkout, in $NOTVM_LAB
# (default ~/notvm-lab); nothing there is ever committed. See docs/lab-vm.md.
#
#   scripts/lab-vm.sh create                      download, build and set up the machine, then keep a pristine copy
#   scripts/lab-vm.sh start [--gpu|--3d|--vulkan] [--stealth] [--helper] [--printing] [--usb vendor:product] [--bridge iface] [--opt notvm-option]... [--cpus N] [--mem MiB]
#   scripts/lab-vm.sh ssh [command...]            a shell in the guest, or one command
#   scripts/lab-vm.sh shot <file.png>             a picture of the guest's screen
#   scripts/lab-vm.sh bridge-ip                   with start --bridge: find the guest's address on the LAN (ssh port 22 there)
#   scripts/lab-vm.sh status | stop | reset
#   scripts/lab-vm.sh provision | snapshot        install the packages again in a running machine; make it the pristine copy
#
# It never opens a window, and only stops the machine it started itself (by the pid it recorded).
set -eu

REPO=$(cd "$(dirname "$0")/.." && pwd)
LAB=${NOTVM_LAB:-$HOME/notvm-lab}
NOTVM=${NOTVM_BIN:-$REPO/build/notvm.app/Contents/Helpers/notvm}
FIRMWARE=${NOTVM_FIRMWARE:-$REPO/build/notvm.app/Contents/Resources/notvm-efi.fd}
PORT=${LAB_SSH_PORT:-2222}
SIZE_GB=${LAB_DISK_GB:-40}
IMAGE_URL=https://cloud.debian.org/images/cloud/trixie/latest
IMAGE=debian-13-generic-arm64.qcow2

DISK=$LAB/lab.img
PRISTINE=$LAB/pristine.img
PIDFILE=$LAB/lab.pid
LOG=$LAB/lab.log
KEY=$LAB/key
KNOWN=$LAB/known_hosts
PROFILE=$LAB/lab.profile
# Present while the machine runs bridged (--bridge): notvm then runs under sudo, vmnet needing root.
BRIDGED=$LAB/lab.bridged
BRIDGE=

die() { echo "lab-vm: $*" >&2; exit 1; }

SSH_OPTS=(-i "$KEY" -p "$PORT" -o IdentitiesOnly=yes -o UserKnownHostsFile="$KNOWN" -o StrictHostKeyChecking=no
  -o LogLevel=ERROR -o ConnectTimeout=3 -o ServerAliveInterval=15)
# Where ssh goes: the forwarded port, or for a bridged machine the address it was given on the LAN (cached by bridge-ip).
ssh_base() {
  if [ -f "$BRIDGED" ] && [ -s "$LAB/bridge.ip" ]; then
    # SSH_OPTS is (-i key -p port ...): the same, with port 22 of the guest's own address
    local opts=("${SSH_OPTS[@]}")
    opts[3]=22
    ssh "${opts[@]}" lab@"$(cat "$LAB/bridge.ip")" "$@"
  else
    ssh "${SSH_OPTS[@]}" lab@127.0.0.1 "$@"
  fi
}

# The address the router gave the bridged guest: found by its MAC (which notvm prints) in the Mac's ARP table, after
# asking every address of the Mac's /24 on that interface, which makes the Mac look up each one.
bridge_ip() {
  local mac want ip base interface
  interface=$(sed -n 's/.*the guest is on \([^ ]*\) with the MAC.*/\1/p' "$LOG" | tail -1)
  mac=$(sed -n 's/.*the guest is on [^ ]* with the MAC \([0-9a-f:]*\).*/\1/p' "$LOG" | tail -1)
  [ -n "$mac" ] || return 1
  # arp prints each byte without a leading zero
  want=$(echo "$mac" | awk -F: '{for (i = 1; i <= NF; i++) { sub(/^0/, "", $i); printf "%s%s", $i, (i < NF ? ":" : "") }}')
  find_in_arp() { arp -an | awk -v w="$want" '{ gsub(/[()]/, "", $2); if ($4 == w) print $2 }' | head -1; }
  ip=$(find_in_arp)
  if [ -z "$ip" ]; then
    base=$(ifconfig "$interface" 2>/dev/null | awk '/inet / && /netmask 0xffffff00/ { n = split($2, o, "."); print o[1] "." o[2] "." o[3] }' | head -1)
    if [ -n "$base" ]; then
      seq 1 254 | xargs -P 32 -I{} ping -c 1 -t 1 "$base.{}" >/dev/null 2>&1 || true
      ip=$(find_in_arp)
    fi
  fi
  [ -n "$ip" ] || return 1
  echo "$ip" >"$LAB/bridge.ip"
  echo "$ip"
}

wait_bridge_ip() { # seconds
  local end=$((SECONDS + $1)) ip
  while [ $SECONDS -lt "$end" ]; do
    if ip=$(bridge_ip) && ssh_base true 2>/dev/null; then echo "guest at $ip"; return 0; fi
    running_pid >/dev/null || return 1
    sleep 5
  done
  return 1
}

# The pid of the machine this script started, if it is still running.
running_pid() {
  [ -f "$PIDFILE" ] || return 1
  local pid
  pid=$(cat "$PIDFILE")
  # A machine run with sudo is root's: kill -0 is refused for it, ps is not.
  if { kill -0 "$pid" 2>/dev/null || [ -f "$BRIDGED" ]; } && ps -p "$pid" -o command= 2>/dev/null | grep -q "notvm"; then
    echo "$pid"
  else
    rm -f "$PIDFILE"
    return 1
  fi
}

wait_ssh() { # seconds
  local end=$((SECONDS + $1))
  while [ $SECONDS -lt "$end" ]; do
    ssh_base true 2>/dev/null && return 0
    running_pid >/dev/null || return 1
    sleep 2
  done
  return 1
}

launch() { # extra notvm options... ; the environment carries NOTVM_3D and the like
  [ -f "$DISK" ] || die "no $DISK: run '$0 create' first"
  if running_pid >/dev/null; then die "already running (pid $(running_pid))"; fi
  if lsof -nP -iTCP:"$PORT" -sTCP:LISTEN >/dev/null 2>&1; then die "port $PORT is in use (another machine?); set LAB_SSH_PORT"; fi
  : >"$LOG"
  rm -f "$KNOWN"
  # A bridged guest has an address of its own on the LAN, so there is nothing to forward (notvm refuses --forward
  # with --bridge), and vmnet wants root: sudo asks for the password here, in the foreground, before the machine goes
  # to the background.
  local forward=(--forward "$PORT:22") runas=()
  if [ -n "$BRIDGE" ]; then
    forward=()
    runas=(sudo)
    sudo -v || die "--bridge needs sudo (vmnet wants root)"
    : >"$BRIDGED"
  else
    rm -f "$BRIDGED"
  fi
  nohup ${runas[@]+"${runas[@]}"} "$NOTVM" --firmware "$FIRMWARE" --disk "$DISK" --cpus "$CPUS" --mem "$MEM" \
    ${forward[@]+"${forward[@]}"} \
    --serial-socket "$LAB/serial.sock" --no-serial-console --no-audio --profile "$PROFILE" "$@" </dev/null >>"$LOG" 2>&1 &
  echo $! >"$PIDFILE"
}

cmd_start() {
  CPUS=${LAB_CPUS:-4}
  MEM=${LAB_MEM:-4096}
  local extra=() mode=none
  BRIDGE=
  while [ $# -gt 0 ]; do
    case $1 in
      --gpu) mode=gpu ;;
      --3d) mode=3d ;;
      --vulkan) mode=vulkan ;;
      --stealth) extra+=(--stealth) ;;
      --helper | --printing) extra+=("$1") ;;
      --usb) extra+=(--usb "$2"); shift ;;
      --bridge) [ $# -ge 2 ] || die "start: --bridge needs an interface (en0)"; BRIDGE=$2; extra+=(--bridge "$2"); shift ;;
      --opt) extra+=("$2"); shift ;; # any other notvm option or value, once each: --opt --guest-layout --opt de
      --cpus) CPUS=$2; shift ;;
      --mem) MEM=$2; shift ;;
      *) die "start: unknown option $1" ;;
    esac
    shift
  done
  if [ "$mode" != none ] && [[ " ${extra[*]:-} " == *" --stealth "* ]]; then
    die "--stealth cannot go with --gpu, --3d or --vulkan: a guest sees that the adapter is virtual"
  fi
  case $mode in
    none) ;;
    gpu) extra+=(--gpu) ;;
    3d) extra+=(--gpu); export NOTVM_3D=1 ;;
    vulkan) extra+=(--gpu); export NOTVM_3D=1 NOTVM_VULKAN=1 ;;
  esac
  # A binary from a checkout (NOTVM_BIN) carries no renderer of its own: use the one build-virgl.sh made, which also
  # has our fixes; Homebrew's lacks them and cannot do Vulkan.
  if [[ $mode == 3d || $mode == vulkan ]] && [ -z "${NOTVM_VIRGL_LIBRARY:-}" ] && [[ $NOTVM != *.app/* ]] &&
    [ -f "$REPO/build/virgl/lib/libvirglrenderer.1.dylib" ]; then
    export NOTVM_VIRGL_LIBRARY=$REPO/build/virgl/lib/libvirglrenderer.1.dylib
    if [ "$mode" = vulkan ]; then
      export RENDER_SERVER_EXEC_PATH=${RENDER_SERVER_EXEC_PATH:-$REPO/build/virgl/libexec/virgl_render_server}
      # Ours (scripts/build-kosmickrisp.sh) if it has been built, else Homebrew's.
      local driver=/opt/homebrew/share/vulkan/icd.d/kosmickrisp_mesa_icd.aarch64.json
      [ ! -f "$REPO/build/kosmickrisp/icd/libvulkan_kosmickrisp.dylib" ] || driver=$REPO/build/kosmickrisp/icd
      export VK_DRIVER_FILES=${VK_DRIVER_FILES:-$driver}
      # A build of ours that is older than a patch does not have it, and would be measured without it.
      if [ "$VK_DRIVER_FILES" -ef "$REPO/build/kosmickrisp/icd" ] &&
        ! (cd "$REPO" && . scripts/release-checks.sh && kosmickrisp_current build/kosmickrisp/icd); then
        echo "warning: build/kosmickrisp is older than the Vulkan patches; run scripts/build-kosmickrisp.sh" >&2
      fi
    fi
  fi
  local t0=$SECONDS
  launch ${extra[@]+"${extra[@]}"}
  if [ -n "$BRIDGE" ]; then
    # No ssh on 127.0.0.1: wait for vmnet to say yes or no, then for the guest to turn up on the LAN.
    local end=$((SECONDS + 60))
    while [ $SECONDS -lt "$end" ] && ! grep -q "the guest is on" "$LOG" && running_pid >/dev/null; do sleep 1; done
    if ! grep -q "the guest is on" "$LOG"; then
      tail -20 "$LOG" >&2
      rm -f "$BRIDGED"
      die "the bridge did not start (see $LOG)"
    fi
    grep -E "bridged to|the guest is on" "$LOG"
    echo "booting; finding it on the LAN (up to 4 minutes)..."
    if wait_bridge_ip 240; then
      echo "up in $((SECONDS - t0)) s (pid $(cat "$PIDFILE"), bridged to $BRIDGE); ssh: $0 ssh"
    else
      die "the guest did not show up on the LAN; try '$0 bridge-ip' later, and look at its lease on the router (log: $LOG)"
    fi
    return 0
  fi
  if wait_ssh 240; then
    echo "up in $((SECONDS - t0)) s (pid $(cat "$PIDFILE"), mode $mode); ssh: $0 ssh"
  else
    tail -20 "$LOG" >&2
    die "the machine did not come up (see $LOG)"
  fi
}

cmd_stop() {
  local pid
  pid=$(running_pid) || { echo "not running"; return 0; }
  # A bridged machine runs as root (see launch): so do the requests and the kill that reach it.
  local as=()
  [ -f "$BRIDGED" ] && as=(sudo)
  ${as[@]+"${as[@]}"} "$NOTVM" ctl "$DISK" shutdown >/dev/null 2>&1 || true
  for _ in $(seq 1 40); do ps -p "$pid" >/dev/null 2>&1 || break; sleep 1; done
  if ps -p "$pid" >/dev/null 2>&1; then
    ${as[@]+"${as[@]}"} "$NOTVM" ctl "$DISK" stop >/dev/null 2>&1 || true
    sleep 2
    ps -p "$pid" >/dev/null 2>&1 && ${as[@]+"${as[@]}"} kill "$pid"
  fi
  # What the machine wrote as root is the user's again, for the next start without --bridge.
  if [ -f "$BRIDGED" ]; then
    sudo chown "$(id -un)" "$DISK" "$DISK".* 2>/dev/null || true
    rm -f "$BRIDGED" "$LAB/bridge.ip"
  fi
  rm -f "$PIDFILE"
  echo "stopped"
}

cmd_status() {
  local pid
  if pid=$(running_pid); then
    if [ -f "$BRIDGED" ]; then
      echo "running, pid $pid, bridged: ssh to $(cat "$LAB/bridge.ip" 2>/dev/null || echo '(address not found yet: bridge-ip)')"
      sudo "$NOTVM" ctl "$DISK" status 2>&1 | head -5 || true
    else
      echo "running, pid $pid, ssh port $PORT"
      "$NOTVM" ctl "$DISK" status 2>&1 | head -5 || true
    fi
    if ssh_base true 2>/dev/null; then echo "ssh: answers"; else echo "ssh: does not answer (yet)"; fi
  else
    echo "not running"
  fi
}

cmd_reset() {
  [ -f "$PRISTINE" ] || die "no pristine copy; run '$0 create'"
  running_pid >/dev/null && cmd_stop
  rm -f "$DISK" "$DISK.nvram" "$DISK.suspend" "$DISK.tpm" "$DISK.identity"
  cp -c "$PRISTINE" "$DISK"
  for ext in nvram tpm; do
    if [ -f "$PRISTINE.$ext" ]; then cp -c "$PRISTINE.$ext" "$DISK.$ext"; fi
  done
  echo "reset to the pristine copy"
}

# ---- create ------------------------------------------------------------------------------------------------------

make_credentials() {
  mkdir -p "$LAB"
  chmod 700 "$LAB"
  if [ ! -f "$KEY" ]; then ssh-keygen -q -t ed25519 -N "" -C notvm-lab -f "$KEY"; fi
  chmod 600 "$KEY"
  # The machine's disk is as large as its profile says (500 GB if it says nothing): make it the size made here.
  printf 'disk_bytes = %s\n' $((SIZE_GB << 30)) >"$PROFILE"
  if [ ! -f "$LAB/credentials" ]; then
    (umask 077
     printf 'user=lab\npassword=%s\n' "$(openssl rand -base64 24 | tr -d '/+=\n' | head -c 24)" >"$LAB/credentials")
  fi
  chmod 600 "$LAB/credentials"
}

fetch_image() {
  local dir=$LAB/dl/debian-generic
  mkdir -p "$dir"
  [ -f "$dir/SHA512SUMS" ] || curl -fsSL -o "$dir/SHA512SUMS" "$IMAGE_URL/SHA512SUMS"
  local want
  want=$(awk -v f="$IMAGE" '$2 == f {print $1}' "$dir/SHA512SUMS")
  [ -n "$want" ] || die "SHA512SUMS does not list $IMAGE"
  if [ ! -f "$dir/$IMAGE" ]; then
    curl -fSL -o "$dir/$IMAGE.part" "$IMAGE_URL/$IMAGE"
    mv "$dir/$IMAGE.part" "$dir/$IMAGE"
  fi
  [ "$(shasum -a 512 "$dir/$IMAGE" | awk '{print $1}')" = "$want" ] || die "$dir/$IMAGE does not have the published SHA-512"
  echo "image checked against Debian's SHA512SUMS"
}

make_disk() {
  [ -f "$DISK" ] && return 0
  local src=$LAB/dl/debian-generic/$IMAGE
  # scripts/fetch-distro.py reads qcow2 (the app's `img convert` is raw and .ndisk only); the disk comes out sparse.
  python3 - "$REPO/scripts/fetch-distro.py" "$src" "$DISK.part" "$SIZE_GB" <<'PY'
import importlib.util, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("fd", sys.argv[1])
fd = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fd)
fd.convert(sys.argv[2], sys.argv[3], int(sys.argv[4]) << 30)
PY
  mv "$DISK.part" "$DISK"
}

# First-boot settings are written into the disk before it ever runs, where cloud-init looks for its NoCloud seed:
# a CD labelled cidata arrives too late (cloud-init decides at the start of boot, before USB drives exist), and a
# seed served over the network through the SMBIOS serial number was not found by Debian's image. Needs debugfs
# (brew install e2fsprogs), which writes into an ext4 image without mounting it.
seed_disk() {
  local debugfs pass pub dir=$LAB/seed offset
  debugfs=$(brew --prefix e2fsprogs 2>/dev/null)/sbin/debugfs
  [ -x "$debugfs" ] || die "needs debugfs: brew install e2fsprogs"
  pass=$(sed -n 's/^password=//p' "$LAB/credentials")
  pub=$(cat "$KEY.pub")
  rm -rf "$dir"
  mkdir -p "$dir"
  (umask 077
   cat >"$dir/user-data" <<EOF
#cloud-config
hostname: lab
ssh_pwauth: true
disable_root: true
users:
  - name: lab
    gecos: lab
    shell: /bin/bash
    groups: [sudo, video, render, audio, input]
    sudo: "ALL=(ALL) NOPASSWD:ALL"
    lock_passwd: false
    ssh_authorized_keys:
      - $pub
chpasswd:
  expire: false
  users:
    - {name: lab, password: "$pass", type: text}
EOF
   printf 'instance-id: notvm-lab-1\nlocal-hostname: lab\n' >"$dir/meta-data")
  # the root file system is the largest partition of the image's GPT
  offset=$(python3 -I - "$DISK" <<'PY'
import struct, sys
f = open(sys.argv[1], "rb")
f.seek(512)
head = f.read(92)
lba, count, size = struct.unpack_from("<QII", head, 72)
f.seek(lba * 512)
best = (0, 0)
for _ in range(count):
    entry = f.read(size)
    first, last = struct.unpack_from("<QQ", entry, 32)
    if entry[:16] != bytes(16) and last - first > best[0]:
        best = (last - first, first)
print(best[1] * 512)
PY
  )
  "$debugfs" -w -f - "$DISK?offset=$offset" >/dev/null <<EOF
mkdir /var/lib/cloud
mkdir /var/lib/cloud/seed
mkdir /var/lib/cloud/seed/nocloud
write $dir/user-data /var/lib/cloud/seed/nocloud/user-data
write $dir/meta-data /var/lib/cloud/seed/nocloud/meta-data
sif /var/lib/cloud/seed/nocloud/user-data mode 0100600
EOF
  rm -rf "$dir"
}

provision() {
  ssh_base 'sudo bash -s' <<'EOS'
set -eux
export DEBIAN_FRONTEND=noninteractive
cloud-init status --wait || true
apt-get update
apt-get install -y --no-install-recommends \
  xorg lightdm openbox xterm dbus-x11 x11-utils x11-xserver-utils xdotool \
  mesa-vulkan-drivers libgl1-mesa-dri libglx-mesa0 libegl1 vulkan-tools mesa-utils mesa-utils-bin libvulkan1 \
  glmark2-x11 glmark2-es2-x11 glmark2-drm vkmark \
  pciutils usbutils curl ca-certificates unzip htop drm-info fonts-dejavu-core
apt-get install -y supertuxkart 0ad
# Debian 13's Mesa 25.0 gives the Venus driver no way to present frames (no swapchain, no dma-buf, Vulkan 1.3 only);
# the backports' Venus driver (Mesa 26) does, and offers Vulkan 1.4 as the Arch guest does. Only that package is taken
# from the backports: OpenGL stays on 25.0.
apt-get install -y -t trixie-backports mesa-vulkan-drivers
# a desktop that logs lab in by itself
mkdir -p /etc/lightdm/lightdm.conf.d
cat >/etc/lightdm/lightdm.conf.d/50-lab.conf <<'EOF'
[Seat:*]
autologin-user=lab
autologin-user-timeout=0
autologin-session=openbox
xserver-command=X -s 0 -dpms
EOF
systemctl set-default graphical.target
systemctl enable lightdm
# the virtual machine has a screen only with --gpu; without it the desktop would fail and hold up login
mkdir -p /etc/systemd/system/lightdm.service.d
printf '[Unit]\nConditionPathExists=/dev/dri/card0\n' >/etc/systemd/system/lightdm.service.d/needs-gpu.conf
# let anyone on the guest's X server in (a lab machine), and name Mesa's GL for ssh sessions
cat >>/etc/environment <<'EOF'
DISPLAY=:0
EOF
# cloud-init wrote the network settings for the first boot's MAC address; --stealth gives the machine another
cat >/etc/netplan/50-cloud-init.yaml <<'EOF'
network:
  version: 2
  ethernets:
    any-en:
      match:
        name: "en*"
      dhcp4: true
      dhcp6: true
EOF
chmod 600 /etc/netplan/50-cloud-init.yaml
echo 'network: {config: disabled}' >/etc/cloud/cloud.cfg.d/99-lab-network.cfg
apt-get clean
fstrim -av || true
EOS
}

finish_setup() {
  ssh_base 'sudo bash -c "touch /etc/cloud/cloud-init.disabled; rm -rf /var/lib/apt/lists/*; journalctl --rotate --vacuum-time=1s >/dev/null 2>&1; sync"'
}

# Keep the machine as it is now (stopped first) as the pristine copy that `reset` goes back to.
cmd_snapshot() {
  running_pid >/dev/null && cmd_stop
  cp -c "$DISK" "$PRISTINE.new"
  mv "$PRISTINE.new" "$PRISTINE"
  for ext in nvram tpm; do
    if [ -f "$DISK.$ext" ]; then cp -c "$DISK.$ext" "$PRISTINE.$ext"; fi
  done
  echo "pristine copy replaced"
}

cmd_create() {
  [ -x "$NOTVM" ] || die "no notvm at $NOTVM (set NOTVM_BIN)"
  [ -f "$FIRMWARE" ] || die "no firmware at $FIRMWARE (set NOTVM_FIRMWARE)"
  if [ -f "$PRISTINE" ] && [ -f "$DISK" ]; then
    echo "already created: $DISK (use '$0 reset' to go back to the pristine copy)"
    return 0
  fi
  make_credentials
  fetch_image
  CPUS=4 MEM=6144
  # A run that stopped half way (a package that cannot be installed, say) carries on from its disk.
  if [ ! -f "$LAB/.seeded" ]; then
    rm -f "$DISK"
    make_disk
    seed_disk
    touch "$LAB/.seeded"
  fi
  running_pid >/dev/null || launch --gpu
  wait_ssh 600 || { tail -30 "$LOG" >&2; die "first boot did not reach ssh"; }
  echo "first boot is up; installing packages (this takes a while)"
  provision
  finish_setup
  cmd_stop
  cp -c "$DISK" "$PRISTINE"
  for ext in nvram tpm; do
    if [ -f "$DISK.$ext" ]; then cp -c "$DISK.$ext" "$PRISTINE.$ext"; fi
  done
  echo "created; pristine copy kept. Next: $0 start --3d"
}

case ${1:-} in
  create) shift; cmd_create "$@" ;;
  start) shift; cmd_start "$@" ;;
  ssh) shift; [ -f "$KEY" ] || die "run '$0 create' first"; if [ $# -eq 0 ]; then ssh_base -t; else ssh_base "$@"; fi ;;
  bridge-ip) [ -f "$BRIDGED" ] || die "the machine was not started with --bridge"; bridge_ip ;;
  shot) shift; [ $# -eq 1 ] || die "usage: shot <file.png>"; if [ -f "$BRIDGED" ]; then sudo "$NOTVM" ctl "$DISK" screenshot "$1"; else "$NOTVM" ctl "$DISK" screenshot "$1"; fi ;;
  provision) ssh_base true && provision ;;
  snapshot) cmd_snapshot ;;
  stop) cmd_stop ;;
  status) cmd_status ;;
  reset) cmd_reset ;;
  *) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
