#!/usr/bin/env bash
# Run after official replay and the unmodified portable tape tests.
set -euo pipefail
if [[ $# != 3 || $1 != /* || $2 != /* || $3 != /* || $1 == *:* || $2 == *:* || $3 == *:* ]]; then
    echo 'usage: bash check.sh OFFICIAL_CHECK_DIR TAPE_DIR NEW_TEST_DIR' >&2
    exit 2
fi
here=$(realpath "$(dirname "$0")")
official=$(realpath -e "$1")
tape=$(realpath -e "$2")
project="$official/formal"
grep -Fxq 'replaying WideAudit with --fresh' "$official/replay.log"
test ! -e "$project/.lake/leap"
cmp "$project/RustRoster.lean" "$official/extraction/RustRoster.lean"
cmp "$project/RustRoster.lean" "$here/../../RustRoster.lean"
cmp "$tape/lean.bin" "$tape/rust.bin"
(cd "$project" && sha256sum --quiet -c "$official/model.sha256")
mkdir -- "$3"
cd "$3"
cp "$here/LinearSlice.lean" "$here/LinearAudit.lean" "$project/RustRoster.lean" .
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH LEAN_NUM_THREADS=1
ELAN_TOOLCHAIN=$(<"$project/lean-toolchain")
bin=$(dirname "$(elan which lean)")
LEAN_PATH="$PWD:$(cat "$project/lean.path")"
[[ "$LEAN_PATH" != *"/.lake/leap/"* ]]
"$bin/lean" --version
"$bin/lean" -j1 -DautoImplicit=false -DrelaxedAutoImplicit=false \
    -o LinearSlice.olean -c LinearSlice.c LinearSlice.lean
python3 -B "$here/prepare.py" "$project" "$bin/lean" | tee compilation.log
"$bin/lean" -j1 -t0 -o LinearAudit.olean LinearAudit.lean | tee audit.log
cmp audit.log "$here/declarations.txt"
"$bin/leanchecker" --fresh -v LinearAudit 2>&1 | tee replay.log
grep -Fxq 'replaying LinearAudit with --fresh' replay.log
"$bin/lean" -j1 --run "$here/../TapeCases.lean" tape.bin
cmp tape.bin "$tape/lean.bin"
cmp LinearSlice.lean "$here/LinearSlice.lean"
cmp LinearAudit.lean "$here/LinearAudit.lean"
cmp RustRoster.lean "$project/RustRoster.lean"
sha256sum LinearSlice.lean LinearAudit.lean RustRoster.lean RustRoster.c tape.bin > evidence.sha256
echo 'Proved linear diagnostic agreed with all 864 portable tape cases.'
