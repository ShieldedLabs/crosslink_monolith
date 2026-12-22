#!/usr/bin/env bash
# Compare the extracted Rust artifact, the generated Lean functions and
# the list model using a finished stock v5 kernel check.
set -euo pipefail
if [[ $# != 2 || $1 != /* || $2 != /* || $1 == *:* || $2 == *:* ]]; then
    echo "usage: bash tape.sh OFFICIAL_CHECK_DIR NEW_OUTPUT_DIR" >&2
    exit 2
fi
here=$(realpath "$(dirname "$0")")
official=$(realpath -e "$1")
project="$official/formal"
extract="$official/extraction"
top=$(realpath "$here/../../../..")
mkdir -- "$2"
work=$(realpath "$2")
grep -Fxq 'replaying WideAudit with --fresh' "$official/replay.log"
test ! -e "$project/.lake/leap"
cmp "$extract/src/lib.rs" "$top/engine/compact/src/lib.rs"
cmp "$extract/RustRoster.lean" "$here/../RustRoster.lean"
cmp "$project/RustRoster.lean" "$extract/RustRoster.lean"
# Match every overlay module, including generated models and hand bridges.
# LevelRows is run as a separate fixture generator by kernel.sh.
for src in "$here/../"*.lean; do
    [[ ${src##*/} == LevelRows.lean ]] && continue
    cmp "$src" "$project/${src##*/}"
done
for k in geometry level intro phase outer binding decode paths; do
    cmp "$project/Rust${k^}.lean" "$official/controllers/$k/Rust${k^}.lean"
done
for module in RustWhirLookup RustWhirConfig RustNonce RustWalk RustAdapters RustChecked RustCheckedRows RustCheckedFold RustInstance RustEquations; do
    for src in "$here/../$module/"*.lean; do
        cmp "$src" "$project/$module/${src##*/}"
    done
done
cmp "$official/audit.log" "$here/../declarations.txt"
cd "$project"
sha256sum --quiet -c "$official/model.sha256"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<lean-toolchain)
LEAN_PATH="$(cat lean.path):$PWD"
[[ $LEAN_PATH != *"/.lake/leap/"* ]]
lean=$(elan which lean)
"$lean" --run "$here/TapeCases.lean" "$work/lean.bin"

# Link the exact rlib built by translate.py with the same pinned compiler.
# This is a test adapter outside the proof format and the kernel audit.
pins="$top/verification/rust/extraction.toml"
export RUSTUP_HOME="${ROSTER_TOOL_HOME:-$top/verification/rust/.toolchain}/rustup"
export RUSTUP_TOOLCHAIN RUSTUP_AUTO_INSTALL=0
RUSTUP_TOOLCHAIN=$(python3 -c 'import sys,tomllib;print(tomllib.load(open(sys.argv[1],"rb"))["pins"]["nightly"])' "$pins")
commit=$(python3 -c 'import sys,tomllib;print(tomllib.load(open(sys.argv[1],"rb"))["pins"]["rustc"])' "$pins")
rustc -vV | grep -Fx "commit-hash: $commit"
rustc --edition=2024 --target=x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes \
    --extern rust_roster="$extract/librust_roster.rlib" "$here/tape.rs" -o "$work/emit"
cd "$work"
./emit > rust.bin
cmp lean.bin rust.bin
sha256sum rust.bin lean.bin
