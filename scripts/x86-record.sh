#!/bin/sh
# Check notvm-x86's interpreter against an x86-64 processor: Rosetta on an Apple silicon Mac, or the
# real one on x86-64 Linux.
#
#   scripts/x86-record.sh            write tests/x86/recorded/integer.bin again
#   scripts/x86-record.sh 2000000    only compare that many random cases, keeping nothing
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

arch=""
[ "$(uname)" = Darwin ] && arch="-arch x86_64"
# shellcheck disable=SC2086
clang $arch -O1 -Wall -o "$work/record" "$root/tests/x86/record.c"

run() {
    cargo test -q --manifest-path "$root/Cargo.toml" -p notvm-x86 --release --test reference "$1" -- --ignored --exact --nocapture
}

# A batch at a time: a case is 448 bytes, so this keeps under 100 MB on disk.
batch=100000
total=${1:-0}
if [ "$total" = 0 ]; then
    X86_INPUTS="$work/inputs" X86_CASES=12000 X86_SEED=1 run write_inputs
    "$work/record" "$work/inputs" "$work/results"
    X86_RESULTS="$work/results" X86_SAVE=1 run compare_results

    # The static program, and what the same work prints built for the Mac itself.
    if [ "$(uname)" = Darwin ]; then
        clang -arch x86_64 -O2 -ffreestanding -fno-builtin -mno-sse -mno-mmx -mpopcnt -fno-jump-tables \
            -fno-stack-protector -nostdlib -static -Wl,-e,_start "$root/tests/x86/program.c" -o "$work/program"
        segedit "$work/program" -extract __TEXT __text "$root/tests/x86/recorded/program.bin"
        clang -O2 "$root/tests/x86/program.c" -o "$work/native"
        "$work/native" > "$root/tests/x86/recorded/program.txt"
    fi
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
