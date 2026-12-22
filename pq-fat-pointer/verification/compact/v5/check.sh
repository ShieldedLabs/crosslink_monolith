#!/usr/bin/env bash
# Use a fresh directory. Dependency pins and the original register remain shared.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [OLD_FIXTURES]" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
if [[ $# == 2 ]]; then
    old=$(realpath -e "$2")
else
    old="$work/old"
    bash "$here/../../protocol/issued-only/native.sh" "$old"
fi
bash "$here/kernel.sh" "$work/check"
cmp "$work/check/audit.log" "$here/declarations.txt"
bash "$here/cases/tape.sh" "$work/check" "$work/tape"
bash "$here/cases/linear/check.sh" "$work/check" "$work/tape" "$work/linear"
bash "$here/cases/native.sh" "$work/native" "$old"
cd "$work/check/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<lean-toolchain)
LEAN_PATH=$(<lean.path)
lean=$(elan which lean)
"$lean" -s 1048576 --run "$here/cases/OodCases.lean" "$work/ood.bin"
cmp "$work/native/ood.bin" "$work/ood.bin"
# The four translated backends have expensive whole-packet cases. Run
# independent evaluations in parallel, then require the complete ordered
# transcript from every backend. Only the independent reader emits requests.
mkdir requests "$work/parts"
run_part() {
    local method=$1 name=$2
    # The physical reader repeatedly materializes long retained prefixes.
    # The proved linear constructor is confined to this test path.
    if [[ "$method" == physical || "$method" == binding ]]; then
        local -x LEAN_PATH="$work/linear:$LEAN_PATH"
    fi
    "$lean" -j1 -s 1048576 --run "$here/cases/DriverCases.lean" "$method" \
        "$work/native/output/s1" "$name" > "$work/parts/$method-$name.tsv" || return 1
    printf 'Completed %s %s\n' "$method" "$name"
}
export -f run_part
export lean here work
jobs=${V5_CHECK_JOBS:-4}
[[ "$jobs" =~ ^[1-9][0-9]*$ ]] || { echo "Expected a positive V5_CHECK_JOBS" >&2; exit 2; }
{
    for method in binding physical scheduled mixed; do
        for name in valid changed-opening changed-root changed-hint gates; do
            echo "$method $name"
        done
    done
    echo 'record full'
} | xargs -n 2 -P "$jobs" bash -c 'run_part "$1" "$2"' _
cmp "$work/parts/record-full.tsv" "$here/cases/mixed.tsv"
for method in mixed scheduled physical binding; do
    cat "$work/parts/$method-"{gates,changed-hint,changed-root,changed-opening,valid}.tsv > "$work/$method.tsv"
    cmp "$work/$method.tsv" "$here/cases/mixed.tsv"
done
(
    ulimit -v 8388608
    "$work/native/target/release/examples/compact_decisions" requests "$here/cases/mixed.tsv"
) > "$work/decisions.tsv"
cmp "$work/decisions.tsv" "$work/mixed.tsv"
bash "$here/cases/storage.sh" "$work/check" "$work/native" "$work/storage"
echo 'V5 checks complete. Independent Lean, the translated Rust driver with four Lean backends and native Rust agree.'
