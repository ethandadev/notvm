#!/bin/bash
# Leave a machine with 3D at work for hours and write down its memory and its hangs: a KDE desktop whose windows are
# opened, moved and closed, glmark2, vkmark, a game, and now and then a suspend and a resume, in turn.
#
#   scripts/soak-3d.sh prepare              put KDE and the desktop's settings into the test machine (downloads 250 MB)
#   scripts/soak-3d.sh run [HOURS]          24 if nothing is said; needs a machine that is prepared and off
#   scripts/soak-3d.sh report FILE.csv      what a run found, also while it goes on
#
# The machine is the one of scripts/lab-vm.sh, so that script's variables say which ($NOTVM_LAB, $LAB_SSH_PORT, $NOTVM_BIN
# and so on). Also: SOAK_MODE=vulkan|3d, SOAK_DESKTOP=plasma|plasmax11, SOAK_SUSPEND=N (every Nth round; 0 for never),
# SOAK_OUT (a folder for soak.csv, and pictures, samples and logs of what hung), SOAK_FREE_MB (40000; the run ends when
# the Mac has less room than that).
#
# A step that does not end in its time, a guest that no longer answers, a screen that no longer changes when it should,
# and an end of the machine or of its render server each count as a hang; the machine is then started afresh. Memory is
# the footprint of notvm without the guest's own, and that of the render server. It starts from nothing with each new
# process, so growth is told within one "life": the time from a start or a resume to the next.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
VM=$HERE/lab-vm.sh
LAB=${NOTVM_LAB:-$HOME/notvm-lab}
NOTVM=${NOTVM_BIN:-$HERE/../build/notvm.app/Contents/Helpers/notvm}
MODE=${SOAK_MODE:-vulkan}
DESKTOP=${SOAK_DESKTOP:-plasma}
SUSPEND=${SOAK_SUSPEND:-3}
OUT=${SOAK_OUT:-$LAB/soak-$(date +%m%d-%H%M)}
CSV=$OUT/soak.csv
DISK=$LAB/lab.img

ctl() { "$NOTVM" ctl "$DISK" "$@"; }
say() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*"; }

# within SECONDS COMMAND...: 124 if it took longer (macOS has no timeout(1)).
within() {
    perl -e 'my $s = shift; my $p = fork // die; if (!$p) { setpgrp; exec @ARGV or exit 127 }
        $SIG{ALRM} = sub { kill "TERM", -$p; sleep 1; kill "KILL", -$p; waitpid $p, 0; exit 124 };
        alarm $s; waitpid $p, 0; exit($? & 127 ? 128 + ($? & 127) : $? >> 8)' "$@"
}

# guest SECONDS SCRIPT: run it in the guest, in the desktop's session.
guest() {
    local limit=$1
    shift
    within "$limit" "$VM" ssh "[ -f ~/.soak-session ] && . ~/.soak-session; $*"
}

# ---- the machine ---------------------------------------------------------------------------------------------------

prepare() {
    "$VM" start "--$MODE" || exit 1
    "$VM" ssh 'set -e
        sudo apt-get update -q
        sudo DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends plasma-desktop kwin-x11 \
            kwin-wayland dbus-user-session konsole kate dolphin systemsettings glmark2-x11 glmark2-wayland vkmark supertuxkart' || exit 1
    set_up_desktop
    "$VM" stop
}

# Log in to Plasma at the start, never lock, never sleep, and show no first steps. The machine's image names an X display
# for everybody, for tests over ssh; KWin would take that as a sign to draw into a window of it.
set_up_desktop() {
    "$VM" ssh "set -e
        sudo sed -i /^DISPLAY=/d /etc/environment
        sudo mkdir -p /etc/lightdm/lightdm.conf.d
        printf '[Seat:*]\nautologin-user=lab\nautologin-session=$DESKTOP\n' | sudo tee /etc/lightdm/lightdm.conf.d/90-soak.conf >/dev/null
        mkdir -p ~/.config ~/.config/supertuxkart/config-0.10
        printf '[Daemon]\nAutolock=false\nLockOnResume=false\n' >~/.config/kscreenlockerrc
        printf '[AC][SuspendAndShutdown]\nAutoSuspendAction=0\n[AC][Display]\nTurnOffDisplayWhenIdle=false\nDimDisplayWhenIdle=false\n' >~/.config/powerdevilrc
        printf '[General]\nloginMode=emptySession\n' >~/.config/ksmserverrc"
}

# The renderer's process and the machine's: lab-vm.sh knows the outer one, which only watches.
machine_pid() {
    local outer inner
    outer=$(cat "$LAB/lab.pid" 2>/dev/null) || return 1
    inner=$(pgrep -P "$outer" 2>/dev/null | head -1)
    echo "${inner:-$outer}"
}
server_pid() { pgrep -P "$(machine_pid)" -f virgl_render_server 2>/dev/null | head -1; }

# megabytes PID [CATEGORY TO LEAVE OUT]: from the list of what the memory is for. The one number macOS gives for a
# process (phys_footprint) holds the guest's memory too, more of it than the list names.
megabytes() {
    [ -n "${1:-}" ] || { echo ""; return; }
    footprint -p "$1" -f bytes 2>/dev/null | awk -v out="${2:-}" '
        $NF == "TOTAL" { total = $1 }
        out != "" && index($0, out) { less += $1 }
        END { if (total != "") printf "%d", (total - less) / 1048576 }'
}

# Wait for the desktop, and keep what programs need to draw on it.
wait_desktop() {
    guest 100 'rm -f ~/.soak-session; for i in $(seq 90); do
        p=$(pgrep -n -u lab plasmashell) && [ -n "$(tr "\0" "\n" </proc/$p/environ | grep ^DISPLAY=)" ] && break; sleep 1; done
        [ -n "$p" ] || exit 1
        tr "\0" "\n" </proc/$p/environ | grep -E "^(DISPLAY|WAYLAND_DISPLAY|XAUTHORITY|XDG_RUNTIME_DIR|DBUS_SESSION_BUS_ADDRESS|XDG_SESSION_TYPE)=" |
            sed "s/^/export /" >~/.soak-session'
}

start() {
    if ! "$VM" start "--$MODE" >"$OUT/start.txt" 2>&1; then say "does not start: $(tail -1 "$OUT/start.txt")"; return 1; fi
    wait_desktop || { say "the desktop does not come"; return 1; }
}

# ---- the steps: each ends well or is a hang --------------------------------------------------------------------------

# How much of the screen is new since the last picture is not measured, only whether it is the same to the byte.
screen_changes() {
    ctl screenshot "$OUT/a.png" 640 >/dev/null 2>&1 || return 1
    "$@"
    for _ in 1 2 3 4 5 6; do
        sleep 1
        ctl screenshot "$OUT/b.png" 640 >/dev/null 2>&1 || return 1
        cmp -s "$OUT/a.png" "$OUT/b.png" || return 0
    done
    return 1
}

# Every step finds the desktop empty: a program that still runs would show nothing new when it is started again.
close_windows() {
    guest 30 'for how in TERM KILL; do pkill -$how -x "konsole|dolphin|kate|systemsettings"; sleep 2; done
        pgrep -x plasmashell >/dev/null'
}

step_windows() {
    local app
    for app in konsole "dolphin /usr" "kate /etc/services" systemsettings; do
        screen_changes guest 20 "setsid -f $app >/dev/null 2>&1 </dev/null" || { echo "the screen stood still at $app"; return 1; }
        sleep 1
        # Move it to a side, the other side, the whole screen; type; go through the windows and the desktop's own effects.
        for key in meta+left meta+right meta+pageup meta+pagedown; do ctl key "$key" >/dev/null 2>&1; sleep 0.7; done
        # Not into Kate: with a text that was changed it asks before it goes, and stays.
        [ "${app%% *}" = kate ] || ctl type "soak" >/dev/null 2>&1
        for key in alt+tab meta+w esc; do ctl key "$key" >/dev/null 2>&1; sleep 1; done
        for i in 1 2 3 4 5 6 7 8; do ctl move $((200 * i)) $((100 * i)) >/dev/null 2>&1; done
    done
    close_windows || { echo "the desktop is gone"; return 1; }
}
step_glmark2() {
    guest 150 'glmark2 -s 1024x768 -b build:duration=8 -b texture:duration=8 -b shading:duration=8 -b bump:duration=8 \
        -b desktop:duration=8 -b buffer:duration=8 -b terrain:duration=8 -b jellyfish:duration=8 >~/glmark2.txt 2>&1
        sed -n "s/.*glmark2 Score: *//p" ~/glmark2.txt | grep .' >"$OUT/said" || { echo "no score"; return 1; }
    echo "score $(tail -1 "$OUT/said")"
}
step_vkmark() {
    [ "$MODE" = vulkan ] || { echo "no Vulkan"; return 0; }
    guest 120 'vkmark -s 1024x768 -b vertex:duration=10 -b texture:duration=10 -b desktop:duration=10 >~/vkmark.txt 2>&1
        grep -qi "llvmpipe" ~/vkmark.txt && { echo "drawn by the CPU"; exit 1; }
        sed -n "s/.*vkmark Score: *//p" ~/vkmark.txt | grep .' >"$OUT/said" || { echo "no score: $(tail -1 "$OUT/said")"; return 1; }
    echo "score $(tail -1 "$OUT/said")"
}
step_game() {
    guest 200 'timeout -k 5 170 supertuxkart --windowed --screensize=1280x720 --no-start-screen --track=hacienda --numkarts=5 \
        --profile-time=60 >~/stk.txt 2>&1; code=$?; grep -o "Average FPS: *[0-9.]*\|average fps[^,]*" ~/stk.txt | tail -1; [ $code -eq 0 ]' \
        >"$OUT/said" || { echo "the game did not end by itself"; return 1; }
    tail -1 "$OUT/said"
}
# The desktop with a window open goes to disk and comes back, and still draws.
step_suspend() {
    guest 20 'setsid -f konsole >/dev/null 2>&1 </dev/null; sleep 3' || { echo "no window"; return 1; }
    local outer
    outer=$(cat "$LAB/lab.pid")
    within 120 "$NOTVM" ctl "$DISK" suspend >"$OUT/said" 2>&1 || { echo "suspend: $(tail -1 "$OUT/said")"; return 1; }
    for _ in $(seq 60); do ps -p "$outer" >/dev/null 2>&1 || break; sleep 1; done
    ps -p "$outer" >/dev/null 2>&1 && { echo "still there a minute after it was suspended"; return 1; }
    cp "$LAB/lab.log" "$OUT/before-suspend.log"
    within 260 "$VM" start "--$MODE" >"$OUT/start.txt" 2>&1 || { echo "resume: $(tail -1 "$OUT/start.txt")"; return 1; }
    screen_changes guest 20 "setsid -f dolphin >/dev/null 2>&1 </dev/null" || { echo "the screen stood still after the resume"; return 1; }
    close_windows
}

# Hours of work must not fill the Mac: says why not to go on. A disk whose file takes much more room than it is long, or
# little room left on the Mac, has ended in a crash of the whole Mac before.
no_room() {
    local free blocks size
    free=$(df -m "$OUT" | awk 'END { print $4 }')
    [ "$free" -ge "${SOAK_FREE_MB:-40000}" ] || { echo "only $free MB are free on the Mac"; return 0; }
    read -r blocks size < <(stat -f '%b %z' "$DISK")
    [ $((blocks / 2048 - size / 1048576)) -le 1024 ] || { echo "the disk takes $((blocks / 2048)) MB for $((size / 1048576))"; return 0; }
    return 1
}

# ---- the run ---------------------------------------------------------------------------------------------------------

round=0 life=1 hangs=0 server=""
begun=$(date +%s)

# line STEP SECONDS RESULT WORDS
line() {
    local pid free
    pid=$(machine_pid)
    free=$(guest 10 "awk '/MemAvailable/ {print int(\$2 / 1024)}' /proc/meminfo" 2>/dev/null)
    printf '%s,%s,%s,%s,%s,%s,%s,%s,%s,"%s"\n' "$(date +%FT%T)" $(($(date +%s) - begun)) "$round" "$life" "$1" "$2" \
        "$(megabytes "$pid" 'untagged (VM_ALLOCATE)')" "$(megabytes "$(server_pid)")" "$free" "$3${4:+: ${4//\"/}}" >>"$CSV"
}

# Keep what can be known of a hang, and start afresh.
hung() {
    hangs=$((hangs + 1))
    local to=$OUT/hang-$hangs pid
    mkdir -p "$to"
    say "HANG $hangs in $1: $2 (see $to)"
    pid=$(machine_pid)
    echo "$1: $2" >"$to/what.txt"
    ctl screenshot "$to/screen.png" >"$to/screenshot.txt" 2>&1
    sample "$pid" 2 -file "$to/notvm.txt" >/dev/null 2>&1
    [ -n "$(server_pid)" ] && sample "$(server_pid)" 2 -file "$to/server.txt" >/dev/null 2>&1
    guest 15 'sudo dmesg | tail -80; tail -20 ~/glmark2.txt ~/vkmark.txt ~/stk.txt' >"$to/guest.txt" 2>&1
    cp "$LAB/lab.log" "$to/lab.log"
    "$VM" stop >/dev/null 2>&1
    # A state that did not come back would not the next time either.
    [ -f "$DISK.suspend" ] && mv "$DISK.suspend" "$to/state.suspend"
    life=$((life + 1))
    start || { say "gives up: it does not start any more"; return 1; }
    server=$(server_pid)
}

do_step() {
    local name=$1 t0=$SECONDS words result=ok
    # Not $(...) around the step: a program left behind in it would hold the pipe open.
    "step_$name" >"$OUT/words" 2>&1 || result=HANG
    words=$(tail -1 "$OUT/words")
    if [ "$result" = ok ] && ! guest 30 true; then result=HANG words="the guest does not answer"; fi
    if [ "$name" = suspend ] && [ "$result" = ok ]; then
        life=$((life + 1)) server=$(server_pid)
    elif [ "$result" = ok ] && [ "$(server_pid)" != "$server" ]; then
        result=HANG words="the render server ended"
    fi
    if grep -q "the 3D renderer crashed" "$LAB/lab.log"; then result=HANG words="the renderer crashed"; fi
    line "$name" $((SECONDS - t0)) "$result" "$words"
    say "round $round $name: $result ${words:+($words) }$(tail -1 "$CSV" | cut -d, -f7,8 | tr , /) MB"
    [ "$result" = ok ] || hung "$name" "$words"
}

run() {
    local hours=${1:-24} end words
    mkdir -p "$OUT"
    echo 'time,seconds,round,life,step,took,notvm_mb,server_mb,guest_free_mb,result' >"$CSV"
    end=$(awk -v h="$hours" -v now="$(date +%s)" 'BEGIN { printf "%d", now + h * 3600 }')
    # A signal may come in a step, whose own words go to a file.
    exec 3>&1
    trap 'exec >&3; say "stopped"; "$VM" stop; report "$CSV"; exit 1' INT TERM
    say "$hours h of $DESKTOP with $MODE; writes to $OUT"
    rm -f "$DISK.suspend"
    start || { "$VM" stop; exit 1; }
    server=$(server_pid)
    line start 0 ok
    while [ "$(date +%s)" -lt "$end" ]; do
        round=$((round + 1))
        for name in windows glmark2 vkmark game suspend; do
            [ "$(date +%s)" -lt "$end" ] || break
            if [ "$name" = suspend ] && { [ "$SUSPEND" = 0 ] || [ $((round % SUSPEND)) != 0 ]; }; then continue; fi
            if words=$(no_room); then say "ends early: $words"; break 2; fi
            do_step "$name" || break 2
        done
    done
    "$VM" stop
    report "$CSV"
}

# Steps, hangs, and how the memory of each life went: the first round fills caches, so growth is from the end of the
# second to that of the last.
report() {
    awk -F, 'NR > 1 {
        n++; last = $2; if ($0 ~ /HANG/) { hang++; what = what "\n  " $1 " " $5 " " $10 }
        if ($5 == "start") next
        l = $4; if (!(l in rounds) || $3 != seen[l]) { rounds[l]++; seen[l] = $3 }
        if (l > lives) lives = l
        if (rounds[l] <= 2 || !(l in a)) { a[l] = $7; b[l] = $8; at[l] = $2 }
        z[l] = $7; y[l] = $8; until[l] = $2
        if ($7 + 0 > most) most = $7 + 0; if ($8 + 0 > most_server) most_server = $8 + 0
    } END {
        printf "%.1f h, %d steps, %d hangs%s\n", last / 3600, n - 1, hang, what
        printf "most: notvm %d MB (without the guest'"'"'s memory), render server %d MB\n", most, most_server
        for (l = 1; l <= lives; l++) if (rounds[l] > 2)
            printf "life %d, %d rounds: notvm %d to %d MB, render server %d to %d MB in %.1f h\n",
                l, rounds[l], a[l], z[l], b[l], y[l], (until[l] - at[l]) / 3600
        exit hang > 0
    }' "$1"
}

case ${1:-} in
    prepare) prepare ;;
    run) shift; run "$@" ;;
    report) report "$2" ;;
    *) sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'; exit 2 ;;
esac
