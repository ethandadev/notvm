#!/bin/zsh
# Renders the notvm reel: exports the cue list, synthesises the sound from it, renders the
# picture in 2 s segments on a pool of parallel jobs, joins them and lays the sound under it.
#   ./render.sh [OUT.mp4] [JOBS]
set -euo pipefail
cd "${0:A:h}"
out="${1:-out/notvm-reel.mp4}"
jobs="${2:-10}"
swift build -c release 2>&1 | tail -1
mkdir -p out/segments
rm -f out/segments/seg*(N) out/segments/list.txt
length=46
seg=2
n=$(( length / seg ))
start=$SECONDS
.build/release/NotvmFilm --cues audio/cues.json
python3 audio/make_sound.py audio/cues.json out/sound.wav
for ((i = 0; i < n; i++)); do echo "file 'seg$i.mp4'" >> out/segments/list.txt; done
# the laptop segments are the slow ones: start them first so the pool finishes together
order=(8 9 10 0 1 2 3 4 5 6 7 11 12 13 14 15 16 17 18 19 20 21 22)
print -l $order | xargs -P $jobs -I{} zsh -c \
  ".build/release/NotvmFilm --from \$(( {} * $seg )) --to \$(( ({} + 1) * $seg )) --out out/segments/seg{}.mp4 > out/segments/seg{}.log 2>&1"
ffmpeg -y -hide_banner -loglevel error -f concat -safe 0 -i out/segments/list.txt -i out/sound.wav \
  -map 0:v -map 1:a -c:v copy -c:a aac -b:a 320k -ar 48000 -shortest -movflags +faststart "$out"
elapsed=$(( SECONDS - start ))
frames=$(( length * 60 ))
echo "rendered $frames frames in ${elapsed}s wall, $(( elapsed * 1000 / frames )) ms per frame wall, $jobs jobs -> $out"
