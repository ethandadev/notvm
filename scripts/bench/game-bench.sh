#!/bin/bash
# Runs one game benchmark N times inside the lab VM (see docs/lab-vm.md) with the Mac's load sampled alongside, and
# keeps every run's output. The VM must be running already (scripts/lab-vm.sh start --gpu|--3d|--vulkan).
#   scripts/bench/game-bench.sh <mode> <test> [runs] [outdir]
# <mode> is only a label for the files; tests: glmark2, glmark2-es2, vkmark, stk, 0ad, 0ad-vk (needs --vulkan)
set -eu
REPO=$(cd "$(dirname "$0")/../.." && pwd)
MODE=$1; TEST=$2; RUNS=${3:-3}; OUT=${4:-${BENCH_OUT:-/tmp/notvm-bench}}
mkdir -p "$OUT"
LAB=${NOTVM_LAB:-$HOME/notvm-lab}
PID=$(cat "$LAB/lab.pid")
RES=${BENCH_RES:-1280x720}
if [[ $TEST == 0ad* ]]; then   # put the mod and the recorded game in the guest
  COPYFILE_DISABLE=1 tar --no-xattrs -C "$REPO/scripts/bench" -cf - 0ad-fpslog 0ad-replay 2>/dev/null | "$REPO/scripts/lab-vm.sh" ssh \
    'mkdir -p ~/.local/share/0ad/mods /tmp/x && tar -C /tmp/x -xf - 2>/dev/null; rm -rf ~/.local/share/0ad/mods/fpslog ~/0ad-replay; mv /tmp/x/0ad-fpslog ~/.local/share/0ad/mods/fpslog; mv /tmp/x/0ad-replay ~/0ad-replay'
fi

[ "$TEST" != 0ad-vk ] || ZEROAD_BACKEND=-conf=rendererbackend:vulkan

case $TEST in
  glmark2)     CMD="glmark2 -s $RES" ;;
  glmark2-es2) CMD="glmark2-es2 -s $RES" ;;
  vkmark)      CMD="vkmark -s $RES --present-mode mailbox" ;;
  # 30 s of the game driving itself round a fixed track with fixed AI karts, windowed at a fixed size
  stk)         CMD="rm -rf ~/.config/supertuxkart/config-0.10/*.log; supertuxkart --profile-time=30 --screensize=$RES -w --track=lighthouse --numkarts=4 --seed=1 --no-start-screen" ;;
  # 0 A.D.: the recorded two-AI game (scripts/bench/0ad-replay) played in a window at 1280x720; the fpslog mod fast-forwards to
  # 300 s of game time, then counts frames for 40 s of wall time and quits
  0ad|0ad-vk)  CMD="cd /tmp && pyrogenesis -mod=public -mod=fpslog -replay-visual=/home/lab/0ad-replay/commands.txt -conf=xres:${RES%x*} -conf=yres:${RES#*x} -conf=windowed:true -conf=vsync:false ${ZEROAD_BACKEND:-} 2>&1 | grep -a -E 'FPSLOG|ERROR'" ;;
  *) echo "unknown test $TEST" >&2; exit 2 ;;
esac

for i in $(seq "${BENCH_FIRST:-1}" $((${BENCH_FIRST:-1} + RUNS - 1))); do
  f=$OUT/$MODE-$TEST-$i
  python3 -I "$REPO/scripts/bench/hostsample.py" "$PID" 2 >"$f.host" &
  S=$!
  sleep 3   # let it get a baseline sample
  # a run that has not ended after BENCH_LIMIT seconds is a hang: it is abandoned and said so in its output
  "$REPO/scripts/lab-vm.sh" ssh "$CMD" >"$f.out" 2>&1 &
  W=$!
  end=$((SECONDS + ${BENCH_LIMIT:-900}))
  while kill -0 "$W" 2>/dev/null; do
    if [ $SECONDS -ge $end ]; then kill "$W" 2>/dev/null || true; echo "(HUNG: abandoned after ${BENCH_LIMIT:-900} s)" >>"$f.out"; break; fi
    sleep 2
  done
  wait "$W" 2>/dev/null || true
  kill "$S"; wait "$S" 2>/dev/null || true
  echo "$MODE $TEST run $i: $(grep -h -E 'glmark2 Score|vkmark Score|average FPS|Average FPS|FPS' "$f.out" | tail -1)  host: $(cat "$f.host")"
  sleep 5
done
