#!/bin/bash
# Throw random OpenGL command streams at virglrenderer with the patches in patches/virglrenderer, on the Mac's own
# OpenGL, under AddressSanitizer: fuzz/virgl/streams.c says what they are.
#
#   scripts/fuzz-virgl.sh build                 the library and the fuzzer (also after a change of a patch)
#   scripts/fuzz-virgl.sh fuzzer                only the fuzzer again
#   scripts/fuzz-virgl.sh run [SECONDS] [JOBS]  an hour with one process if nothing is said
#   scripts/fuzz-virgl.sh again FILE            one input once more; SAY=1 shows shaders and the library's words
#
# Everything is under $NOTVM_FUZZ_OUT (default build/fuzz-virgl): what falls over is kept in found/, the inputs that
# reached something new in corpus/. Needs what build-virgl.sh needs, and `brew install llvm`: Apple's clang has no
# libFuzzer.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${NOTVM_FUZZ_OUT:-$ROOT/build/fuzz-virgl}
LLVM=${LLVM:-$(brew --prefix llvm)/bin}
export ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1:quarantine_size_mb=64:abort_on_error=0:log_path="$OUT/said/fault"

fuzzer() {
    local source
    source=$(echo "$OUT"/virgl-work/virglrenderer-*/src)
    # shellcheck disable=SC2046 # several options
    "$LLVM/clang" -fsanitize=address,fuzzer -g -O1 -I"$source" -I"$OUT/virgl-work/build/src" \
        $(pkg-config --cflags epoxy) "$ROOT/fuzz/virgl/streams.c" "$OUT/virgl/lib/libvirglrenderer.a" \
        $(pkg-config --libs epoxy) -framework OpenGL -framework IOSurface -framework CoreFoundation -o "$OUT/streams"
    echo "built $OUT/streams"
}

build() {
    # The library's asserts are out, as in what the app carries (a release build): what one guards must hold by itself.
    NOTVM_VIRGL_OUT=$OUT CC=$LLVM/clang \
        CFLAGS="-fsanitize=address,fuzzer-no-link -fno-omit-frame-pointer -g -O1" LDFLAGS="-fsanitize=address" \
        NOTVM_VIRGL_MESON="-Dvenus=false -Db_lundef=false --default-library=static" \
        "$ROOT/scripts/build-virgl.sh"
    fuzzer
}

run() {
    mkdir -p "$OUT/corpus" "$OUT/found" "$OUT/said"
    # Short inputs choose nothing, so begin with some long ones of noise.
    if [ -z "$(ls -A "$OUT/corpus")" ]; then
        for n in $(seq 1 60); do head -c $((n * 200)) /dev/urandom >"$OUT/corpus/noise-$n"; done
    fi
    # A fault ends one process of a fork run, not the search. The GPU is shared with whoever uses the Mac: low priority.
    cd "$OUT"
    exec nice -n 15 ./streams -fork="${2:-1}" -ignore_crashes=1 -ignore_timeouts=1 -ignore_ooms=1 -timeout=60 \
        -rss_limit_mb=6000 -max_len=12000 -len_control=0 -max_total_time="${1:-3600}" -artifact_prefix=found/ corpus
}

case ${1:-} in
    build) build ;;
    fuzzer) fuzzer ;;
    run) shift; run "$@" ;;
    again) shift; export ASAN_OPTIONS=${ASAN_OPTIONS%:log_path=*}; exec "$OUT/streams" -timeout=60 "$@" ;;
    *) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
