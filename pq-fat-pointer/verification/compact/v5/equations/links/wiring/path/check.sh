#!/usr/bin/env bash
# Call.Correct must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/PathStep" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
b9cce1ed032bc4a0a03001f0f021d32c85a251d6ef9d81cb6e766cd321e7650c  src.rs
6af0881f7fa10d4ebb13ed43a47b491788c37e40602b307f1d2ce7cd13c4632d  path.fragment
END
charon rustc --sysroot default --preset=aeneas --start-from crate::root --dest-file path_step.llbc -- --crate-type lib --crate-name path_step --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace PathStep -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . path_step.llbc
cmp Types.lean PathStep/Types.lean
cmp Funs.lean PathStep/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types Funs Bits Step Walk Path Addresses Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "PathStep/$f.olean" "PathStep/$f.lean"
done
leanchecker -v PathStep
leanchecker --fresh -v PathStep.Audit
