#!/usr/bin/env bash
# Check only newly built project artifacts. External pinned packages are shared.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mode=official
target=WideChecks
audit=WideAudit
assembly=workspace
while [[ ${1:-} == --* ]]; do
    case "$1" in
        --leap) mode=leap ;;
        --full) target=FullChecks; audit=FullAudit; assembly=full_workspace ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash kernel.sh [--leap] [--full] NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$here/../../../formal/lean-toolchain")
export LEAN_NUM_THREADS=5 RUST_MIN_STACK=8388608 LAKE_ARTIFACT_CACHE=false
export LAKE_CACHE_DIR="$work/cache"
ulimit -c 0
# The native table and transcript projections require the checked patch set.
# An older local checkout can still lack the projected loops. Setup only
# applies the missing pinned patches and refuses a mismatched base.
bash "$here/../../../engine/setup.sh"
python3 "$here/translate.py" "$work/extraction"
python3 "$here/controllers.py" "$work/controllers"
python3 "$here/whir_config.py" "$work/whir"
python3 "$here/nonce.py" "$work/nonce"
python3 "$here/whir_checked.py" "$work/whir-checked"
python3 "$here/walk.py" "$work/walk"
python3 "$here/adapters.py" "$work/adapters"
python3 "$here/instance.py" "$work/instance"
python3 "$here/equations.py" "$work/equations"
python3 "$here/entry.py" "$work/entry"
python3 "$here/exit.py" "$work/exit"
python3 "$here/dispatch.py" "$work/dispatch"
if [[ $target == FullChecks ]]; then
    python3 "$here/getters.py" "$work/getters"
    python3 "$here/equations/reduce/projection/regenerate.py" "$here/../../.." "$work/reduction" --links
fi
python3 "$here/$assembly.py" "$work/formal"
cd "$work/formal"
{
    find . -path './.lake' -prune -o -name '*.lean' -type f -print0 |
        sort -z | xargs -0 sha256sum
    sha256sum lakefile.toml lake-manifest.json *modules.txt lean-toolchain
} > "$work/model.sha256"
if [[ $mode == leap ]]; then
    leap build --offline -j5 "$target" | tee "$work/build.log"
    exec leap --offline lean "$audit.lean"
fi

bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH"
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build "$target" | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
# Put the actual olean roots first. The source directory also contains Pilot/.
LEAN_PATH="$(cat lean.path):$PWD"
if [[ $LEAN_PATH == *"/.lake/leap/"* || -e .lake/leap ]]; then
    echo "unexpected Leap artifacts" >&2
    exit 1
fi
while IFS= read -r mod; do
    test -s ".lake/build/lib/lean/${mod//./\/}.olean"
done < modules.txt
# Generate the native table fixture from Lean and compare every query row.
"$bin/lean" --run "$here/LevelRows.lean" > "$work/level-rows.txt"
sed -n '/^const QUERY_ROWS:/,/^\];$/p' "$here/../../../engine/src/flat/v5/level_tests.rs" |
    sed '1d;$d' | diff -u "$work/level-rows.txt" -
if [[ $audit == FullAudit ]]; then
    diff -u "$here/declarations.txt" <("$bin/lean" -t0 WideAudit.lean) > "$work/wide.diff"
fi
"$bin/lean" -t0 -o "$audit.olean" "$audit.lean" | tee "$work/audit.log"
if [[ $audit == FullAudit ]]; then
    cmp "$here/full-declarations.txt" "$work/audit.log"
fi
"$bin/leanchecker" --fresh -v "$audit" 2>&1 | tee "$work/replay.log"
grep -Fxq "replaying $audit with --fresh" "$work/replay.log"
sha256sum --quiet -c "$work/model.sha256"
echo "Fresh stock Lean v5 check and replay completed."
