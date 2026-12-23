#!/usr/bin/env bash
# Lookup.Batch must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/Call" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
7810b809a76886dc07f03c5d7bfc04ac36d0d416abf403099312a6620a746df8  src.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::root --dest-file call.llbc -- --crate-type lib --crate-name rust_call --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustCall -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . call.llbc
cmp Types.lean Call/Types.lean
cmp Funs.lean Call/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types Funs Bridge Plan Correct Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Call/$f.olean" "Call/$f.lean"
done
leanchecker -v Call
leanchecker --fresh -v Call.Audit
