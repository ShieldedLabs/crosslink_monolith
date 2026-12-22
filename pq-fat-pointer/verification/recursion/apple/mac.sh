#!/bin/bash
# Run the pinned recursion checks on macOS without editing them.
#
# The team's scripts target x86-64 Linux: bash 4 or later and GNU coreutils. macOS ships
# bash 3.2 and BSD tools, so this wrapper
#   * starts the unmodified scripts with `bash -O extglob` (their `@(a|b)` tests),
#   * puts a two-line `ln` on the path that maps GNU `ln -sT` to BSD `ln -sh`,
#   * repeats the steps of compare.sh itself, because that script asks for a 64 MiB
#     stack with `ulimit -s 65536` and macOS caps the limit 16 KiB lower; the stack is
#     raised to the hard limit here instead. The steps are otherwise the same.
# check.sh uses bash-4 associative arrays and the host replay needs the Aeneas
# dependency tree; neither is run here, and that is reported, not skipped silently.
#
# The `guard` step builds apple/RecGuard.lean on top of the model just replayed, in the
# same new project, prints apple/GuardAudit.lean and replays it with leanchecker --fresh.
#
# usage: bash mac.sh NEW_ABSOLUTE_DIRECTORY [model|guard|full|cases|compare|all]
set -eu
here=$(cd "$(dirname "$0")/.." && pwd -P)
case "${1:-}" in /*) ;; *) echo "usage: bash mac.sh NEW_ABSOLUTE_DIRECTORY [model|guard|full|cases|compare|all]" >&2; exit 2;; esac
what=${2:-all}
mkdir -- "$1"
work=$(cd "$1" && pwd -P)
mkdir "$work/shim"
cat > "$work/shim/ln" <<'SHIM'
#!/bin/sh
if [ "$1" = "-sT" ]; then shift; exec /bin/ln -sh "$@"; fi
exec /bin/ln "$@"
SHIM
chmod +x "$work/shim/ln"
export PATH="$work/shim:$PATH"
cd "$here"
if [ "$what" = model ] || [ "$what" = all ]; then
  bash -O extglob kernel.sh "$work/model" stock > "$work/model.log" 2>&1
  cmp declarations.txt "$work/model/audit.log"
  echo "Model replayed with the stock toolchain and leanchecker --fresh; declarations match"
fi
if [ "$what" = full ] || [ "$what" = all ]; then
  bash -O extglob kernel.sh "$work/full" stock full > "$work/full.log" 2>&1
  cmp full/declarations.txt "$work/full/audit.log"
  echo "Full-parent modules replayed; declarations match"
fi
# MODEL names an existing model replay to build on (default: this run's). The guard step
# adds RecGuard.lean, GuardAudit.lean and one lakefile entry inside that replay's project.
if [ "$what" = guard ] || [ "$what" = all ]; then
  stock=${MODEL:-$work/model}
  cmp "$stock/audit.log" declarations.txt
  (
    unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
    export ELAN_TOOLCHAIN LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$stock/cache" LEAN_NUM_THREADS=6
    ELAN_TOOLCHAIN=$(cat "$stock/formal/lean-toolchain")
    bin=$(dirname "$(elan which lean)")
    cd "$stock/formal"
    test ! -e .lake/leap
    test ! -e RecGuard.lean
    cp "$here/apple/RecGuard.lean" "$here/apple/GuardAudit.lean" .
    printf '\n[[lean_lib]]\nname = "RecGuard"\n' >> lakefile.toml
    "$bin/lake" --no-cache build RecGuard > "$work/guard-build.log" 2>&1
    test -s .lake/build/lib/lean/RecGuard.olean
    mkdir "$work/guard"
    export LEAN_PATH
    LEAN_PATH="$work/guard:$("$bin/lake" env printenv LEAN_PATH)"
    case "$LEAN_PATH" in *"/.lake/leap/"*) echo "unexpected Leap path" >&2; exit 1;; esac
    "$bin/lean" -t0 -o "$work/guard/GuardAudit.olean" GuardAudit.lean > "$work/guard-audit.log"
    "$bin/leanchecker" --fresh -v GuardAudit > "$work/guard-replay.log" 2>&1
    grep -Fxq "replaying GuardAudit with --fresh" "$work/guard-replay.log"
    cmp RecGuard.lean "$here/apple/RecGuard.lean"
  )
  cmp "$here/apple/declarations.txt" "$work/guard-audit.log"
  echo "RecGuard built on the replayed model, audited and replayed with leanchecker --fresh"
fi
if [ "$what" = cases ] || [ "$what" = all ]; then
  bash -O extglob cases.sh "$work/rust" > "$work/rust.log" 2>&1
  tail -2 "$work/rust.log" | head -1
  echo "Native observations match cases.sha256"
fi
if [ "$what" = compare ] || [ "$what" = all ]; then
  stock=${MODEL:-$work/model}
  cases=${CASES:-$work/rust/cases}
  mkdir "$work/checked"
  cmp "$stock/audit.log" declarations.txt
  unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
  export ELAN_TOOLCHAIN LEAN_PATH
  ELAN_TOOLCHAIN=$(cat "$stock/formal/lean-toolchain")
  bin=$(dirname "$(elan which lean)")
  LEAN_PATH="$stock/audit:$(cat "$stock/lean.path")"
  case "$LEAN_PATH" in *"/.lake/leap/"*) echo "unexpected Leap path" >&2; exit 1;; esac
  export LEAN_ABORT_ON_PANIC=1 LEAN_NUM_THREADS=5
  ulimit -s "$(ulimit -H -s)"
  ulimit -c 0
  cd "$stock/formal"
  test ! -e .lake/leap
  mkdir "$work/checked/control"
  for f in shapes.tsv profiles.tsv trees.tsv a1-0.paths a1-0.calls a1-0.checks; do
    cp "$cases/$f" "$work/checked/control/"
  done
  python3 -B - "$work/checked/control/a1-0.calls" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
data = bytearray(path.read_bytes())
if data[96] != 0:
    raise ValueError("Unexpected counter in the control")
data[96] = 1
path.write_bytes(data)
PY
  if "$bin/lean" --run "$here/RecCases.lean" "$work/checked/control" > "$work/checked/control.log" 2>&1; then
    echo "The checker accepted an incorrect counter" >&2
    exit 1
  else
    test "$?" = 1
  fi
  grep -Fxq 'uncaught exception: wire 0 12' "$work/checked/control.log"
  echo "Negative control rejected at call 0, column 12"
  "$bin/lean" --run "$here/RecCases.lean" "$cases" > "$work/checked/agreement.txt" 2>&1
  cmp "$here/agreement.txt" "$work/checked/agreement.txt"
  echo "Lean recomputation of the native observations matches agreement.txt"
fi
