#!/bin/zsh
# Renders the notvm film: exports the cue list, synthesises the sound from it, renders the picture
# in 2 s segments on a few parallel jobs, joins them and lays the sound under it.
#   ./render.sh [OUT.mp4] [JOBS]
set -euo pipefail
cd "${0:A:h}"
out="${1:-out/notvm-film.mp4}"
jobs="${2:-4}"
seg=2
swift build -c release 2>&1 | tail -1
mkdir -p out/segments "${out:h}"
rm -f out/segments/seg*(N) out/segments/list.txt
start=$SECONDS
.build/release/NotvmFilm --cues audio/cues.json
length=$(python3 -c 'import json; print(json.load(open("audio/cues.json"))["length"])')
python3 audio/make_sound.py audio/cues.json out/sound.wav
frames=$(( length * 60 ))
frames=${frames%.*}
n=$(( (frames + seg * 60 - 1) / (seg * 60) ))
for ((i = 0; i < n; i++)); do echo "file 'seg$i.mp4'" >> out/segments/list.txt; done
seq 0 $(( n - 1 )) | xargs -P $jobs -I{} zsh -c \
  "from=\$(( {} * $seg )); to=\$(( ({} + 1) * $seg )); (( to > $length )) && to=$length; .build/release/NotvmFilm --from \$from --to \$to --out out/segments/seg{}.mp4 > out/segments/seg{}.log 2>&1"
ffmpeg -y -hide_banner -loglevel error -f concat -safe 0 -i out/segments/list.txt -i out/sound.wav \
  -map 0:v -map 1:a -c:v copy -c:a aac -b:a 320k -ar 48000 -shortest -movflags +faststart "$out"
elapsed=$(( SECONDS - start ))
echo "rendered $frames frames in ${elapsed}s, $jobs jobs -> $out"
