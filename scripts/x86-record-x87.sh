#!/bin/sh
# Check notvm-x86's x87 against an x86-64 processor: Rosetta on an Apple silicon Mac, or the real
# one on x86-64 Linux.
#
#   scripts/x86-record-x87.sh            write tests/x86/recorded/x87.bin again
#   scripts/x86-record-x87.sh 2000000    only compare that many random cases, keeping nothing
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

arch=""
[ "$(uname)" = Darwin ] && arch="-arch x86_64"
# shellcheck disable=SC2086
clang $arch -O1 -Wall -o "$work/record" "$root/tests/x86/x87record.c"

run() {
    cargo test -q --manifest-path "$root/Cargo.toml" -p notvm-x86 --release --test x87 "$1" -- --ignored --exact --nocapture
}

# A batch at a time: a case is 480 bytes, so this keeps under 100 MB on disk.
batch=100000
total=${1:-0}
if [ "$total" = 0 ]; then
    X87_INPUTS="$work/inputs" X87_CASES=48000 X87_SEED=1 run write_inputs
    "$work/record" "$work/inputs" "$work/results"
    X87_RESULTS="$work/results" X87_SAVE=1 run compare_results
else
    seed=2
    failed=0
    while [ "$total" -gt 0 ]; do
        n=$((total < batch ? total : batch))
        X87_INPUTS="$work/inputs" X87_CASES=$n X87_SEED=$seed run write_inputs
        "$work/record" "$work/inputs" "$work/results"
        X87_RESULTS="$work/results" run compare_results || failed=1
        total=$((total - n))
        seed=$((seed + 1))
    done
    exit "$failed"
fi
