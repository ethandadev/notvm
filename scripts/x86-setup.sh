#!/bin/sh
# Sets up an arm64 Linux guest to run x86_64 Linux programs, with box64 or FEX-Emu. `notvm guest x86-setup` sends this
# script to a running machine over ssh; it can also be run by hand inside the guest:
#
#   sh x86-setup.sh plan   box64|fex [rootfs]   says what it would do, and changes nothing
#   sh x86-setup.sh apply  box64|fex [rootfs]   does it (needs root or passwordless sudo)
#   sh x86-setup.sh check  box64|fex            runs a tiny x86_64 program, built into this script, to see that it works
#   sh x86-setup.sh remove box64|fex            takes off what apply put on
#
# Nothing is fetched except through apt, whose packages are signed:
#   box64  Debian's own package (Debian 13 has box64 0.3.4 in main; Ubuntu's universe has one on recent releases). With
#          no box64 in the guest's apt sources the script stops: it does not download unsigned binaries.
#   fex    FEX-Emu's Ubuntu PPA (ppa:fex-emu/fex), whose signing key is pinned here by its fingerprint. Ubuntu only:
#          FEX is not packaged for Debian, and the PPA's packages are built against Ubuntu's libraries.
#   rootfs (fex only) FEX's x86_64 root file system, fetched by FEX's own FEXRootFSFetcher, which checks the image
#          against the hash in FEX's list. That hash is FEX's, not pinned here.
#
# Both register a binfmt_misc handler, so an x86_64 program then runs by its name, like any other.

set -eu

# Setting up and removing go on to their end when the connection to the guest is lost (a closed window, a stopped ssh):
# apt cut off halfway leaves packages half installed. The work runs on its own, writing to a file that is followed here.
case ${1:-} in
  apply | remove)
    if [ -z "${X86_SETUP_WORKER:-}" ]; then
      log=$(mktemp)
      # A lost connection ends this shell at its next write, by tail's failure or by a signal: the log goes either way.
      # The worker keeps writing to the file it has open.
      trap 'rm -f "$log"' EXIT
      trap 'exit 1' HUP PIPE TERM
      X86_SETUP_WORKER=1 nohup sh "$0" "$@" >"$log" 2>&1 </dev/null &
      worker=$!
      tail -n +1 -f --pid="$worker" "$log"
      status=0
      wait "$worker" || status=$?
      exit "$status"
    fi
    ;;
esac

MODE=${1:-plan}
ENGINE=${2:-box64}
ROOTFS=${3:-}

FEX_PPA_FINGERPRINT=EDB98BFE8A2310DC9C4A376E76DBFEBEA206F5AC
FEX_KEYRING=/etc/apt/keyrings/fex-emu.gpg
FEX_SOURCES=/etc/apt/sources.list.d/fex-emu.list

# A static x86_64 ELF of 171 bytes that writes "hello from x86_64" with the write system call and exits: no libraries,
# so it says whether the emulator and binfmt_misc work and nothing else.
HELLO_X86=f0VMRgIBAQAAAAAAAAAAAAIAPgABAAAAeABAAAAAAABAAAAAAAAAAAAAAAAAAAAAAAAAAEAAOAABAAAAAAAAAAEAAAAFAAAAAAAAAAAAAAAAAEAAAAAAAAAAQAAAAAAAqwAAAAAAAACrAAAAAAAAAAAQAAAAAAAAuAEAAAC/AQAAAEiNNRAAAAC6EgAAAA8FuDwAAAAx/w8FaGVsbG8gZnJvbSB4ODZfNjQK

say() { printf '%s\n' "$*"; }
die() { printf 'x86-setup: %s\n' "$*" >&2; exit 1; }

case $MODE in plan | apply | check | remove) ;; *) die "unknown mode $MODE (plan, apply, check or remove)" ;; esac
case $ENGINE in box64 | fex) ;; *) die "unknown engine $ENGINE (box64 or fex)" ;; esac
[ -z "$ROOTFS" ] || [ "$ROOTFS" = rootfs ] || die "unexpected $ROOTFS"
[ -z "$ROOTFS" ] || [ "$ENGINE" = fex ] || die "a root file system is for FEX; box64 uses the guest's own libraries"

[ "$(uname -m)" = aarch64 ] || die "this guest is $(uname -m), not aarch64: x86 programs need no emulator there"
[ -r /etc/os-release ] || die "no /etc/os-release: not a distribution this knows"
# shellcheck disable=SC1091
. /etc/os-release
DISTRO=${ID:-unknown}
CODENAME=${VERSION_CODENAME:-}
PAGE=$(getconf PAGESIZE 2>/dev/null || echo 4096)

if [ "$(id -u)" = 0 ]; then
  SUDO=
elif command -v sudo >/dev/null 2>&1 && sudo -n true >/dev/null 2>&1; then
  SUDO="sudo -n"
elif [ "$MODE" = apply ] || [ "$MODE" = remove ]; then
  die "needs root or passwordless sudo in the guest"
else
  SUDO=
fi
APT="$SUDO env DEBIAN_FRONTEND=noninteractive apt-get -y -q"

# The FEX package that matches the processor: FEX builds one per Arm feature level.
fex_package() {
  flags=$(grep -m1 '^Features' /proc/cpuinfo 2>/dev/null || true)
  case $flags in
    *atomics*) ;;
    *) echo fex-emu-armv8.0; return ;;
  esac
  case $flags in
    *ilrcpc*uscat* | *uscat*ilrcpc*) echo fex-emu-armv8.4 ;;
    *) echo fex-emu-armv8.2 ;;
  esac
}

box64_candidate() {
  apt-cache policy box64 2>/dev/null | sed -n 's/^ *Candidate: *//p' | head -1
}

# An extracted root file system, where FEX keeps them (the older place first).
have_rootfs() {
  for dir in "$HOME"/.fex-emu/RootFS/*/usr "${XDG_DATA_HOME:-$HOME/.local/share}"/fex-emu/RootFS/*/usr; do
    [ -d "$dir" ] && return 0
  done
  return 1
}

binfmt_mounted() { [ -e /proc/sys/fs/binfmt_misc/status ]; }

reload_binfmt() {
  binfmt_mounted || $SUDO mount -t binfmt_misc binfmt_misc /proc/sys/fs/binfmt_misc || true
  if command -v systemctl >/dev/null 2>&1; then $SUDO systemctl restart systemd-binfmt 2>/dev/null || true; fi
}

# The binfmt_misc entry that runs one of these programs, or nothing. It is found by what it runs and not by its name:
# Debian's box64 registers itself as box64, Ubuntu's as x86_64.
handler() {
  for entry in "${BINFMT_DIR:-/proc/sys/fs/binfmt_misc}"/*; do
    for program in "$@"; do
      grep -qs "^interpreter .*/$program\$" "$entry" && { echo "${entry##*/}"; return; }
    done
  done
  return 0
}

engine_handler() {
  if [ "$ENGINE" = box64 ]; then handler box64; else handler FEX FEXInterpreter; fi
}

plan() {
  say "guest: $PRETTY_NAME, aarch64, page size $PAGE"
  [ "$PAGE" = 4096 ] || say "warning: a page size of $PAGE; box64 and FEX are built for 4 KiB pages and may not start"
  if [ -n "$(engine_handler)" ]; then say "already set up: binfmt_misc has $(engine_handler)"; fi
  if [ "$ENGINE" = box64 ]; then
    candidate=$(box64_candidate)
    if [ -z "$candidate" ] || [ "$candidate" = "(none)" ]; then
      say "no box64 in this guest's package lists (apply runs apt-get update first; if it is still missing, this"
      say "script stops there: it does not install box64 from anywhere else)"
      return 0
    fi
    say "would: apt-get update"
    say "would: apt-get install box64 (version $candidate, from $DISTRO's archive; brings the x86_64 C and C++ runtime as"
    say "       its *-amd64-cross packages, about 30 MB on disk in all)"
    say "would: register box64 with binfmt_misc (the package's /usr/lib/binfmt.d/box64.conf, by systemd-binfmt)"
  else
    [ "$DISTRO" = ubuntu ] || {
      say "FEX-Emu is packaged only for Ubuntu (its PPA); this guest is $DISTRO, so it cannot be set up here. Use box64."
      exit 3
    }
    say "would: add FEX-Emu's PPA for $CODENAME (https://ppa.launchpadcontent.net/fex-emu/fex/ubuntu), its signing key"
    say "       fetched from keyserver.ubuntu.com and checked to be $FEX_PPA_FINGERPRINT, as $FEX_KEYRING"
    say "would: apt-get install $(fex_package) fex-emu-binfmt64 (and gnupg, to check the key, if it is missing). apt"
    say "       removes nothing for it: with qemu-user-static, which it conflicts with, this stops"
    say "would: register FEX with binfmt_misc (fex-emu-binfmt64's binfmt.d file, by systemd-binfmt)"
    if [ -n "$ROOTFS" ]; then
      say "would: fetch an x86_64 root file system with FEXRootFSFetcher, as $(id -un), into ~/.local/share/fex-emu (about 500 MB to fetch;"
      say "       FEX checks the image against the hash in its own list)"
    else
      say "no x86_64 root file system (add --rootfs): only static x86_64 programs, or ones whose libraries you provide, run"
    fi
  fi
}

apply_box64() {
  $APT update
  candidate=$(box64_candidate)
  [ -n "$candidate" ] && [ "$candidate" != "(none)" ] || die "no box64 package in this guest's apt sources"
  $APT install --no-install-recommends box64
  reload_binfmt
}

# $had says whether the PPA was there before this run.
fex_failed() {
  [ -z "$had" ] || die "$1"
  $SUDO rm -f "$FEX_SOURCES" "$FEX_KEYRING"
  die "$1; its PPA and signing key have been taken off the guest again"
}

apply_fex() {
  [ "$DISTRO" = ubuntu ] || die "FEX-Emu is packaged only for Ubuntu; this guest is $DISTRO (use box64)"
  [ -n "$CODENAME" ] || die "no VERSION_CODENAME in /etc/os-release"
  $APT update
  command -v gpg >/dev/null 2>&1 || $APT install --no-install-recommends gnupg
  command -v curl >/dev/null 2>&1 || $APT install --no-install-recommends curl ca-certificates
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "https://keyserver.ubuntu.com/pks/lookup?op=get&options=mr&search=0x$FEX_PPA_FINGERPRINT" -o "$tmp/key.asc"
  got=$(gpg --batch --with-colons --show-keys "$tmp/key.asc" 2>/dev/null | awk -F: '$1 == "fpr" { print $10; exit }')
  [ "$got" = "$FEX_PPA_FINGERPRINT" ] || die "the key server gave a key with fingerprint '$got', not $FEX_PPA_FINGERPRINT"
  gpg --batch --dearmor <"$tmp/key.asc" >"$tmp/key.gpg"
  # A PPA that apt cannot use would fail every later apt-get update of the guest, so one added here comes off again.
  had=
  if [ -e "$FEX_SOURCES" ]; then had=yes; fi
  $SUDO install -d -m 0755 /etc/apt/keyrings
  $SUDO install -m 0644 "$tmp/key.gpg" "$FEX_KEYRING"
  echo "deb [signed-by=$FEX_KEYRING] https://ppa.launchpadcontent.net/fex-emu/fex/ubuntu $CODENAME main" |
    $SUDO tee "$FEX_SOURCES" >/dev/null
  $APT update || fex_failed "apt-get update failed with FEX-Emu's PPA for $CODENAME"
  # The emulator's package registers nothing: that is fex-emu-binfmt64's part. It conflicts with qemu-user-static,
  # which is the person's to remove.
  $APT install --no-remove "$(fex_package)" fex-emu-binfmt64 || fex_failed "FEX-Emu could not be installed"
  reload_binfmt
  if [ -n "$ROOTFS" ]; then
    command -v FEXRootFSFetcher >/dev/null 2>&1 || die "no FEXRootFSFetcher after installing $(fex_package)"
    # -y: take the default image for this distribution; -x: extract it rather than keep the SquashFS file. The package
    # brings zenity, and with it installed the fetcher opens a window, over ssh too, and exits 0 having fetched
    # nothing: hence --force-ui=tty, and the look for what it fetched.
    FEXRootFSFetcher -y -x --force-ui=tty
    have_rootfs || die "FEXRootFSFetcher fetched no root file system (its messages are above)"
  fi
}

check() {
  h=$(engine_handler)
  [ -n "$h" ] || die "binfmt_misc has no $ENGINE handler: run apply first"
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  printf '%s' "$HELLO_X86" | base64 -d >"$dir/hello-x86_64"
  chmod +x "$dir/hello-x86_64"
  if [ -n "$(handler box64)" ] && [ -n "$(handler FEX FEXInterpreter)" ]; then
    say "note: box64 and FEX are both registered; the kernel runs an x86_64 program with the one registered last"
  fi
  say "binfmt_misc: $h ($(sed -n 's/^interpreter //p' "/proc/sys/fs/binfmt_misc/$h"))"
  out=$("$dir/hello-x86_64" 2>&1) || die "the x86_64 test program failed: $out"
  case $out in
    *"hello from x86_64"*) say "ok: an x86_64 program ran by its name and printed: hello from x86_64" ;;
    *) die "the x86_64 test program printed something else: $out" ;;
  esac
}

autoremove() {
  if [ -z "$unneeded" ]; then
    $APT autoremove
  else
    say "left installed: packages that nothing needs, some of which were so before this; to clear them: sudo apt-get autoremove"
  fi
}

remove() {
  # autoremove takes every package nothing needs any more. It is run only if there was none before this removal, so
  # that what goes is what the emulator brought.
  unneeded=
  if apt-get -s autoremove 2>/dev/null | grep -q '^Remv '; then unneeded=yes; fi
  if [ "$ENGINE" = box64 ]; then
    $APT remove box64
    autoremove
  else
    # Only what is installed: apt-get refuses the whole command for one name it does not know. A removal that fails
    # stops here, with the PPA still there, so that it can be tried again.
    installed=$(dpkg-query -W -f='${db:Status-Abbrev} ${Package}\n' 'fex-emu-*' 2>/dev/null |
      awk 'substr($1, 2, 1) !~ /[nc]/ { print $2 }')
    # shellcheck disable=SC2086 # one word for each package
    [ -z "$installed" ] || $APT remove $installed
    $SUDO rm -f "$FEX_SOURCES" "$FEX_KEYRING"
    $APT update
    autoremove
    say "left alone: ~/.fex-emu and ~/.local/share/fex-emu (FEX's settings and any root file system); delete them by hand if you want the room back"
  fi
  reload_binfmt
}

case $MODE in
  plan) plan ;;
  apply)
    if [ "$ENGINE" = box64 ]; then apply_box64; else apply_fex; fi
    check
    ;;
  check) check ;;
  remove) remove ;;
esac
