#!/bin/zsh
# Renders the notvm film in parallel segments and joins them.
#   ./render.sh OUT.mp4 [JOBS]
set -euo pipefail
cd "${0:A:h}"
out="${1:-out/picture.mp4}"
jobs="${2:-7}"
swift build -c release 2>&1 | tail -1
mkdir -p out/segments
rm -f out/segments/seg*(N) out/segments/list.txt
length=70
start=$SECONDS
pids=()
for ((i = 0; i < jobs; i++)); do
  from=$(( length * i / jobs )); to=$(( length * (i + 1) / jobs ))
  .build/release/NotvmFilm --from $from --to $to --out out/segments/seg$i.mp4 > out/segments/seg$i.log 2>&1 &
  pids+=$!
  echo "file 'seg$i.mp4'" >> out/segments/list.txt
done
for p in $pids; do wait $p; done
ffmpeg -y -hide_banner -loglevel error -f concat -safe 0 -i out/segments/list.txt -c copy -movflags +faststart "$out"
elapsed=$(( SECONDS - start ))
frames=$(( length * 60 ))
echo "rendered $frames frames in ${elapsed}s wall, $(( elapsed * 1000 / frames )) ms per frame wall, $jobs jobs"
tail -n1 out/segments/seg*.log
