#!/bin/zsh
# Renders stills at the given times: ./stills.sh DIR t1,t2,...
set -euo pipefail
cd "${0:A:h}"
swift build -c release 2>&1 | tail -1
.build/release/NotvmFilm --stills "$2" --stills-dir "$1"
