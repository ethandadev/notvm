#!/bin/sh
# Check notvm-x86's SIMD instructions against an x86-64 processor: Rosetta on an Apple silicon Mac,
# or the real one on x86-64 Linux.
#
#   scripts/x86-record-sse.sh          write tests/x86/recorded/sse.bin again
#   scripts/x86-record-sse.sh 2000     only compare that many random cases of every form, keeping
#                                      nothing
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

arch=""
[ "$(uname)" = Darwin ] && arch="-arch x86_64"
# shellcheck disable=SC2086
clang $arch -O1 -Wall -o "$work/record" "$root/tests/x86/record_sse.c"

run() {
    cargo test -q --manifest-path "$root/Cargo.toml" -p notvm-x86 --release --test sse_reference "$1" -- --ignored --exact --nocapture
}

# A batch at a time: a case is 304 bytes, so this keeps the files small.
batch=200
total=${1:-0}
if [ "$total" = 0 ]; then
    X86_INPUTS="$work/inputs" X86_CASES=48 X86_SEED=1 run write_inputs
    "$work/record" "$work/inputs" "$work/results"
    X86_RESULTS="$work/results" X86_SAVE=1 run compare_results
else
    seed=2
    while [ "$total" -gt 0 ]; do
        n=$((total < batch ? total : batch))
        X86_INPUTS="$work/inputs" X86_CASES=$n X86_SEED=$seed run write_inputs
        "$work/record" "$work/inputs" "$work/results"
        X86_RESULTS="$work/results" run compare_results
        total=$((total - n))
        seed=$((seed + 1))
    done
fi
